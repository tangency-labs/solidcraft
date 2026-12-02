//! Cuts on a sheet made from surfaces (#6748): what a feature that is not sheet metal cuts from
//! the sheet's body is read back onto its flat panels. A cut through the sheet is a cut-out of
//! its flat; a cut that stops on a floor inside the thickness is a pocket, measured from the
//! face on the sheet's surface; a cut through a pocket takes it with the material; what the
//! sheet can't keep is refused, and the sheet stays as it was.

use solidcraft_derive::json;
use solidcraft_develop::prelude::*;
use std::f64::consts::{PI, SQRT_2};

use solidcore_record::{Loop2, Region2, Seg2, Vec2, Vec3};

use super::*;

const T: f64 = 2.0;

/// A session checking each step: each cut is also weighed against what the sheet reads of it.
fn session() -> Session {
    let mut s = Session::default();
    s.set_validation(solidcraft_kernel::Validation::EachStep);
    s
}

/// A plate 100 x 60 x 2 thickened from its top (the sheet's surface, z = 2; the material below).
fn plate() -> Session {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": T, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, T]}));
    s
}

/// A rectangle from `p0` to `p1` sketched `at` mm up the z axis, cut `depth` from there into
/// the plate, down when `down`, else up.
fn engrave(s: &mut Session, name: &str, at: f64, p0: [f64; 2], p1: [f64; 2], depth: f64, down: bool) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": at, "name": name}));
    run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    run(s, "sketch.finish", json!({}));
    let direction = if down { "negative" } else { "positive" };
    run(s, "solid.extrude", json!({"sketch": name, "distance": depth, "operation": "cut", "direction": direction}));
}

fn pockets(s: &mut Session) -> Vec<Value> {
    flat(s)["pockets"].as_array().cloned().unwrap_or_default()
}

fn exact_volume(s: &Session) -> f64 {
    s.model
        .state()
        .bodies
        .iter()
        .find(|b| b.name == "Plate")
        .map_or(f64::NAN, |b| solidcraft_kernel::measure_mass(&b.body).map_or(f64::NAN, |m| m.volume))
}

/// A hole drilled through a folded sheet, in its base or in a flange, is a cut-out of the flat
/// where the panel puts it; the folded part keeps it.
#[test]
fn a_hole_drilled_through_a_folded_sheet_is_a_cut_out_of_its_flat() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v0 = exact_volume(&s);
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "diameter": 10}));
    run(&mut s, "solid.hole", json!({"position": [50, 0, 12], "diameter": 6}));
    let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 2 && (radii[0] - 3.0).abs() < 1e-9 && (radii[1] - 5.0).abs() < 1e-9, "{radii:?}");
    let want = v0 - PI * (25.0 + 9.0) * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    // Unfolded and folded again, the holes stay.
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A vertical base carries a web with two parallel flanges bent down from it. A triangle below
/// the bends clips the free corner of each flange in one Through All cut.
#[test]
fn a_through_all_notch_cuts_both_parallel_flanges() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[2, 30, 12]], "height": 80, "position": "inside"}));
    run(&mut s, "sheet.flange", json!({"edges": [[40, 0, 10], [40, 60, 10]], "height": 20, "position": "inside"}));

    let before_volume = exact_volume(&s);
    let (before_area, before_cutouts) = flat_outline(&mut s);
    let bends = flat(&mut s)["bends"].clone();
    assert_eq!(bends.as_array().unwrap().len(), 3);
    let probes = json!({"body": "Plate", "points": [[70, 1, -5], [70, 59, -5]]});
    let classes = |s: &mut Session| run(s, "inspect.classify_points", probes.clone());
    let before = classes(&mut s);
    assert_eq!(before["results"][0]["class"], "inside");
    assert_eq!(before["results"][1]["class"], "inside");

    run(&mut s, "sketch.create", json!({"name": "Cut", "plane": {"x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.line", json!({"points": [[14, -8], [80, -8], [80, 4]], "closed": true, "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "through_all": true, "direction": "negative", "operation": "cut"}));

    let removed_area = 2.0 * (80.0 - 14.0) * (4.0 - (-8.0)) / 2.0;
    let expected_volume = before_volume - T * removed_area;
    let (after_area, after_cutouts) = flat_outline(&mut s);
    assert!((before_area - after_area - removed_area).abs() < 1e-7, "flat area lost {}", before_area - after_area);
    assert_eq!(after_cutouts, before_cutouts);
    assert_eq!(flat(&mut s)["bends"], bends);

    let check_folded = |s: &mut Session| {
        let volume = exact_volume(s);
        assert!((volume - expected_volume).abs() < 1e-7, "{volume} vs {expected_volume}");
        let after = classes(s);
        assert_eq!(after["results"][0]["class"], "outside");
        assert_eq!(after["results"][1]["class"], "outside");
        let measure = run(s, "inspect.measure", json!({"bodies": ["Plate"]}));
        let body = &measure["bodies"][0];
        // Each clipped corner adds one face, three edges and two net vertices.
        assert_eq!(body["faces"], 28);
        assert_eq!(body["edges"], 70);
        assert_eq!(body["vertices"], 42);
        assert_eq!(body["kernel"]["shells"], 1);
    };
    check_folded(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    check_folded(&mut s);
}

/// An engraving cut 0.5 into the sheet's surface is a pocket down from the flat's face on the
/// surface, its top (z 1.5…2), on its DXF layer; a hole drilled through it is a cut-out of the
/// flat and a hole in the pocket. Cut into the other face, an engraving is a pocket from z 0 to 0.5.
#[test]
fn an_engraving_is_a_pocket_and_a_hole_through_it_takes_it_with_the_material() {
    let mut s = plate();
    engrave(&mut s, "Label", T, [10.0, 10.0], [30.0, 20.0], 0.5, true);
    let v1 = 100.0 * 60.0 * T - 200.0 * 0.5;
    assert!((exact_volume(&s) - v1).abs() < 1e-6 * v1, "{}", exact_volume(&s));
    let p = pockets(&mut s);
    assert!(p.len() == 1 && (p[0]["depth_mm"].as_f64().unwrap_or(0.0) - 0.5).abs() < 1e-9 && p[0]["z1_mm"].as_f64() == Some(T), "{p:?}");
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or("").to_string();
    assert_eq!((lines_on(&dxf, "OUTLINE"), lines_on(&dxf, "POCKET_TOP_Z1.500000_TO_2.000000_MM")), (4, 4), "{dxf}");
    // Through the middle of it.
    run(&mut s, "solid.hole", json!({"position": [20, 15, T - 0.5], "diameter": 4}));
    let v2 = v1 - PI * 4.0 * (T - 0.5);
    assert!((exact_volume(&s) - v2).abs() < 1e-6 * v2, "{} vs {v2}", exact_volume(&s));
    assert_eq!(flat_circles(&mut s).len(), 1);
    let p = pockets(&mut s);
    assert!(p.len() == 1 && p[0]["cutouts"].as_array().map(Vec::len) == Some(1), "{p:?}");
    // The other face.
    engrave(&mut s, "Under", 0.0, [60.0, 10.0], [80.0, 20.0], 0.5, false);
    let p = pockets(&mut s);
    assert!(p.iter().any(|x| x["z0_mm"].as_f64() == Some(0.0) && x["side"] == "bottom"), "{p:?}");
}

/// Engravings from both faces that meet in the thickness cut through where they overlap: the
/// overlap is a cut-out of the flat, the rest of each a pocket from its own face.
#[test]
fn engravings_from_both_faces_that_meet_cut_through_where_they_overlap() {
    let mut s = plate();
    engrave(&mut s, "Top", T, [10.0, 10.0], [30.0, 30.0], 1.2, true);
    engrave(&mut s, "Bottom", 0.0, [20.0, 20.0], [40.0, 40.0], 1.0, false);
    let f = flat(&mut s);
    assert_eq!(f["cutouts"].as_array().map(Vec::len), Some(1), "{f}");
    let p = pockets(&mut s);
    assert_eq!(p.len(), 2, "{p:?}");
    let want = 100.0 * 60.0 * T - 300.0 * 1.2 - 300.0 * 1.0 - 100.0 * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A counterbored hole is a cut-out of the flat and a ring-shaped pocket round it.
#[test]
fn a_counterbore_is_a_cut_out_and_a_ring_pocket() {
    let mut s = plate();
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "type": "counterbore", "diameter": 6, "cb_diameter": 10, "cb_depth": 1}));
    assert_eq!(flat_circles(&mut s).len(), 1);
    let p = pockets(&mut s);
    assert!(
        p.len() == 1 && p[0]["cutouts"].as_array().map(Vec::len) == Some(1) && (p[0]["depth_mm"].as_f64().unwrap_or(0.0) - 1.0).abs() < 1e-9,
        "{p:?}"
    );
    let want = 100.0 * 60.0 * T - PI * 9.0 * T - PI * (25.0 - 9.0) * 1.0;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A corner rounded through the thickness is an arc of the flat's outline.
#[test]
fn a_corner_rounded_through_the_sheet_is_an_arc_of_its_outline() {
    let mut s = plate();
    run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 1]], "radius": 5}));
    assert_eq!(dxf_entities(&mut s), (4, 1, 0));
    let want = 100.0 * 60.0 * T - (25.0 - PI * 25.0 / 4.0) * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

#[test]
fn a_large_base_flange_keeps_a_small_corner_round_in_the_body_and_flat() {
    let mut s = Session::default();
    let (t, r) = (0.7, 3.0);
    rule(&mut s, "Test", t, 0.44, t, t);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [860, 2160]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    let before = exact_volume(&s);
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, t / 2.0]], "radius": r, "tangent_chain": false}));

    // The corner loses the part of an r × r square outside the quarter circle, through the sheet.
    let removed = before - exact_volume(&s);
    let want = t * r * r * (1.0 - PI / 4.0);
    assert!((removed - want).abs() < 1e-6, "removed {removed} mm³, expected {want}");
    assert_eq!(dxf_entities(&mut s), (4, 1, 0));
}

/// A round in an inside corner of a cut-out through the sheet (#20612) gives the corner some of
/// its material back: it is an arc of the cut-out in the flat, as a round on a corner of the
/// sheet's outline is, and the sheet unfolds and folds again with it.
#[test]
fn a_round_in_an_inside_corner_of_a_cut_out_is_an_arc_of_the_cut_out() {
    let want = (100.0 * 60.0 - 30.0 * 20.0 + (1.0 - PI / 4.0) * 9.0) * T;
    // Folded, and with the sheet shown flat.
    for flat in [false, true] {
        let mut s = plate();
        if flat {
            run(&mut s, "sheet.unfold", json!({}));
        }
        engrave(&mut s, "Pocket", T, [30.0, 20.0], [60.0, 40.0], T, true);
        run(&mut s, "solid.fillet", json!({"edges": [[30, 20, 1]], "radius": 3, "tangent_chain": false}));
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "flat {flat}: {} vs {want}", exact_volume(&s));
        assert_eq!(dxf_entities(&mut s), (8, 1, 0), "flat {flat}");
        if !flat {
            run(&mut s, "sheet.unfold", json!({}));
        }
        run(&mut s, "sheet.refold", json!({}));
        assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "flat {flat}: {} vs {want}", exact_volume(&s));
        assert_eq!(dxf_entities(&mut s), (8, 1, 0), "flat {flat}");
    }
}

/// A round in an inside corner of a cut-out that widens through the sheet (a variable radius)
/// gives material back with walls not square to the sheet: refused, and the sheet stays as it was.
#[test]
fn a_round_widening_through_the_sheet_in_an_inside_corner_of_a_cut_out_is_refused() {
    let mut s = plate();
    engrave(&mut s, "Pocket", T, [30.0, 20.0], [60.0, 40.0], T, true);
    let v = exact_volume(&s);
    let p = json!({"edges": [[30, 20, 1]], "type": "variable", "radius": 1, "radius2": 3, "start": [30, 20, 0], "tangent_chain": false});
    let e = s.execute("solid.fillet", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.ends_with("can't be kept in the sheet yet: it reaches a bend or a seam"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// What a sheet can't keep is refused, and the sheet stays as it was: a blind drill point and a
/// chamfered face edge (walls not square to the sheet), a notch through a bend from the edge.
#[test]
fn cuts_a_sheet_cannot_keep_are_refused_with_the_reason() {
    let refused = |cmd: &str, p: Value| {
        let mut s = plate();
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
        let v = exact_volume(&s);
        let e = s.execute(cmd, &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "{cmd}: the sheet changed");
        e
    };
    let e = refused("solid.hole", json!({"position": [50, 30, T], "type": "drilled", "diameter": 4, "depth": 1, "tip_angle": "118 deg"}));
    assert!(e.contains("not square to the sheet"), "{e}");
    let e = refused("solid.chamfer", json!({"edges": [[50, 60, T]], "distance": 0.5}));
    assert!(e.contains("chamfers an edge of the sheet's outline across the thickness"), "{e}");
    let e = refused("solid.box", json!({"corner": [45, -10, -10], "length": 10, "width": 15, "height": 50, "operation": "cut"}));
    assert!(e.contains("reaches the edge of") && e.contains("across a bend"), "{e}");
}

/// A round on an edge of the sheet's outline across the thickness (#19688), on a flat sheet,
/// folded or unfolded, is refused with what to do instead, and the sheet stays as it was. The
/// corner rounded through the thickness instead folds: away from the flange, it takes the part of
/// an r × r square outside the quarter circle through the sheet, as on the sheet folded without it.
#[test]
fn a_round_on_an_outline_edge_across_the_thickness_says_to_round_the_corner_instead() {
    for (folded, unfolded) in [(false, false), (true, false), (true, true)] {
        let mut s = plate();
        if folded {
            run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
        }
        if unfolded {
            run(&mut s, "sheet.unfold", json!({}));
        }
        let v = exact_volume(&s);
        let e = s.execute("solid.fillet", &json!({"edges": [[50, 60, T]], "radius": 0.3})).err().map(|e| e.to_string()).unwrap_or_default();
        let case = format!("folded {folded}, unfolded {unfolded}");
        assert!(e.contains("`Plate`: Fillet1 rounds an edge of the sheet's outline across the thickness"), "{case}: {e}");
        assert!(e.ends_with("can't be kept in sheet metal yet, so round the corner through the thickness instead"), "{case}: {e}");
        assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "{case}: the sheet changed");
    }
    let r = 3.0;
    let mut s = plate();
    run(&mut s, "solid.fillet", json!({"edges": [[100, 60, 1]], "radius": r}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let mut square = plate();
    run(&mut square, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let want = exact_volume(&square) - (1.0 - PI / 4.0) * r * r * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A hole drilled through a plate at a slant is cut from the flat as its shadow, as a shop cuts
/// it: everything whose fiber through the thickness meets the drill, the hull of the drill's
/// ellipses on the plate's two faces. The folded part has the hole as made, square through.
#[test]
fn a_hole_at_a_slant_is_cut_from_the_flat_as_its_shadow() {
    let mut s = plate();
    let (r, tilt) = (4.0, 30f64.to_radians());
    let axis = [tilt.sin(), 0.0, tilt.cos()];
    let base = [50.0 - 10.0 * axis[0], 30.0, 1.0 - 10.0 * axis[2]];
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": base, "axis": axis, "operation": "cut"}));
    let hole = PI * r * r / tilt.cos() + 2.0 * r * T * tilt.tan();
    let want = (100.0 * 60.0 - hole) * T;
    // The outline is a curve through exact points, within the model's tolerance of them.
    assert!((exact_volume(&s) - want).abs() < 1e-5 * hole * T, "{} vs {want}", exact_volume(&s));
}

/// The same slanted hole in a plate 1500 long: the shadow reads the walls in steps of a hundredth
/// of the body's size, at most 1 mm but never under ten times the sag its edges are read within,
/// and past a metre that sag (a ten-thousandth of the size) puts the floor above the cap. The
/// step was clamped between the two and the cut panicked ("min > max"); the floor now wins.
#[test]
fn a_hole_at_a_slant_in_a_plate_over_a_metre_long_is_cut_as_its_shadow() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 1500, "width": 60, "height": T, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [750, 30, T]}));
    let (r, tilt) = (4.0, 30f64.to_radians());
    let axis = [tilt.sin(), 0.0, tilt.cos()];
    let base = [750.0 - 10.0 * axis[0], 30.0, 1.0 - 10.0 * axis[2]];
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": base, "axis": axis, "operation": "cut"}));
    let hole = PI * r * r / tilt.cos() + 2.0 * r * T * tilt.tan();
    let want = (1500.0 * 60.0 - hole) * T;
    assert!((exact_volume(&s) - want).abs() < 1e-3 * hole * T, "{} vs {want}", exact_volume(&s));
}

/// A notch 0.48 square and 0.5 deep cut into the long edge of a base flange 1000 x 200 x 1, from
/// its top face (#20769): a pocket open at the edge, 0.48 x 0.24 of it on the plate, and the
/// sheet loses 0.48 · 0.24 · 0.5 = 0.0576 mm³, as a plain plate does.
#[test]
fn a_small_notch_cut_into_a_large_base_flanges_edge_is_a_pocket() {
    let mut s = session();
    rule(&mut s, "Stock", 1.0, 0.44, 1.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-500, -100], "p1": [500, 100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    let notch = json!({"length": 0.48, "width": 0.48, "height": 0.5, "corner": [-0.24, 99.76, 0.5], "operation": "cut", "targets": ["Plate"]});
    run(&mut s, "solid.box", notch);
    let want = 1000.0 * 200.0 * 1.0 - 0.48 * 0.24 * 0.5;
    assert!((exact_volume(&s) - want).abs() < 1e-9 * want, "{} vs {want}", exact_volume(&s));
    assert_eq!(pockets(&mut s).len(), 1, "{:?}", pockets(&mut s));
}

/// #22818: a 2.9 × 2.9 × 3 mm half-depth edge notch at the flattest spot `(0, 720)` of a 6 mm
/// thick, 2400 mm periodic spline-outline sheet-metal flange must succeed as a pocket and keep
/// the body valid with the exact removed volume (previously refused with "planar regions: not
/// supported yet: a loop whose turning its area does not decide" because the trimmed spline edge
/// on the notch floor was flattened to its chord under the body-scaled reading tolerance).
#[test]
fn a_half_depth_edge_notch_on_a_large_spline_flange_is_a_pocket() {
    let mut s = session();
    rule(&mut s, "Stock", 6.0, 0.44, 6.0, 1.0);
    let outline = json!([[1200, 0], [908, 604], [0, 720], [-908, 604], [-1200, 0], [-788, -524], [0, -880], [788, -524]]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": outline, "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Plate"}));
    let v0 = exact_volume(&s);
    let notch = json!({
        "length": 2.9,
        "width": 2.9,
        "height": 3.0,
        "corner": [-1.45, 720.0 - 1.45, 3.0],
        "operation": "cut",
        "targets": ["Plate"]
    });
    run(&mut s, "solid.box", notch);
    let st = s.model.state();
    let body = &st.bodies.iter().find(|b| b.name == "Plate").expect("Plate").body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.classify_point(Vec3::new(0.0, 719.0, 4.5)).expect("classify notch"), solidcraft_kernel::PointClass::Outside);
    assert_eq!(body.classify_point(Vec3::new(0.0, 719.0, 1.5)).expect("classify below floor"), solidcraft_kernel::PointClass::Inside);
    let removed = v0 - exact_volume(&s);
    let box_half = 2.9 * 1.45 * 3.0;
    assert!((removed - box_half).abs() < 0.05, "removed {removed} vs ~{box_half} mm³");
    let p = pockets(&mut s);
    assert!(p.len() == 1 && (p[0]["depth_mm"].as_f64().unwrap_or(0.0) - 3.0).abs() < 1e-6, "{p:?}");
}

/// A 100 x 60 base flange on XY of the default rule (T 2.5), its metal z 0 to 2.5:
/// 100 · 60 · 2.5 = 15000 mm³.
fn default_plate() -> Session {
    let mut s = session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base", "body_name": "Plate"}));
    assert!((exact_volume(&s) - 15000.0).abs() < 1e-9 * 15000.0, "{}", exact_volume(&s));
    s
}

/// A bore of radius `r`, 20 long, lying along x in the default plate from x 40 to 60 about
/// y = 30, its axis `z` up, cut from it: what the cut says.
fn bore(s: &mut Session, r: f64, z: f64) -> std::result::Result<Value, String> {
    s.execute("solid.cylinder", &json!({"radius": r, "height": 20, "base": [40, 30, z], "axis": "X", "operation": "cut"})).map_err(|e| e.to_string())
}

/// Each hole of the sheet's panels: its extent along its panel's chart's x and y, from its
/// segments' ends, and whether its segments are all lines.
fn panel_holes(s: &Session) -> Vec<(f64, f64, bool)> {
    let Some(sk) = s.model.state().surface_sheets.first().cloned() else { panic!("the plate is a sheet") };
    sk.sheet
        .panels
        .iter()
        .flat_map(|p| p.region.holes.iter())
        .map(|h| {
            let ends: Vec<Vec2> = h.segs.iter().map(|g| g.start()).collect();
            let spread =
                |k: fn(&Vec2) -> f64| ends.iter().map(k).fold(f64::NEG_INFINITY, f64::max) - ends.iter().map(k).fold(f64::INFINITY, f64::min);
            (spread(|p| p.x), spread(|p| p.y), h.segs.iter().all(|g| matches!(g, Seg2::Line { .. })))
        })
        .collect()
}

/// The default plate less a bore R 2 lying in it (see [`bore`]), its axis at `z` within the metal
/// and reaching both faces: its shadow is a slot 20 x 4 through the plate, four lines, 80 of the
/// flat's 6000 mm², and the plate loses 20 · 4 · 2.5 = 200 of its 15000 mm³, 14800 left. Checking
/// each step, the sheet built again weighs no more than the body the bore cut.
fn a_bore_cuts_its_shadow(z: f64) {
    let mut s = default_plate();
    if let Err(e) = bore(&mut s, 2.0, z) {
        panic!("axis at z {z}: {e}");
    }
    let want = 15000.0 - 20.0 * 4.0 * 2.5;
    assert!((exact_volume(&s) - want).abs() < 1e-9 * want, "axis at z {z}: {} vs {want}", exact_volume(&s));
    let (material, outlines, cutouts, cuts, _) = flat_exact(&s);
    assert!(
        (material - 5920.0).abs() < 1e-9 * 6000.0 && (outlines - 6000.0).abs() < 1e-9 * 6000.0 && (cutouts, cuts) == (1, 0),
        "axis at z {z}: the flat holds {material} mm² within {outlines}, {cutouts} cut-outs, {cuts} cuts of the sheet's"
    );
    let holes = panel_holes(&s);
    assert!(holes.len() == 1 && same_size((holes[0].0, holes[0].1), (20.0, 4.0), 1e-9) && holes[0].2, "axis at z {z}: {holes:?}");
}

/// A bore lying in a plate that runs through both its faces is cut from the flat as its shadow,
/// as a shop cuts it square through: every fiber through the thickness that meets the bore. R 2
/// along x from x 40 to 60, its axis at mid-thickness (z 1.25) in the default plate (T 2.5), it
/// reaches z −0.75 to 3.25. The plate's faces, 1.25 from its axis, show it 2 √(2² − 1.25²) =
/// 3.1225 across, but at its axis it is 2 · 2 = 4 across, and every fiber within 2 of the axis
/// meets it there: the flat loses a slot 20 x 4, and the plate 20 · 4 · 2.5 = 200 mm³, 14800
/// left. Read from what its faces show, the plate kept 15000 − 20 · 2.5 · 3.1225 = 14843.875 mm³:
/// the metal the bore took at its axis came back.
#[test]
fn a_bore_lying_in_a_plate_through_both_faces_is_cut_as_its_shadow() {
    a_bore_cuts_its_shadow(1.25);
}

/// The same bore with its axis at z 1 reaches z −1 to 3, both faces still. The faces show it
/// 2 √(2² − 1²) = 3.4641 across at z 0 and 2 √(2² − 1.5²) = 2.6458 across at z 2.5, each narrower
/// than it is at its axis, which lies within the metal (0 < 1 < 2.5): there it is 2 · 2 = 4
/// across, so its shadow is the same slot 20 x 4, 14800 mm³ left.
#[test]
fn a_bore_lying_off_the_middle_of_a_plate_is_cut_as_its_shadow() {
    a_bore_cuts_its_shadow(1.0);
}

/// A bore lying in a plate that doesn't run through it is no cut through the sheet: refused, and
/// the plate stays as it was, 15000 mm³. R 2 with its axis at z −1 reaches z −3 to 1: the face
/// z 0 only, 1.5 short of z 2.5. R 1 at mid-thickness reaches z 0.25 to 2.25: neither face, a
/// hollow inside the metal.
#[test]
fn a_bore_lying_in_a_plate_short_of_either_face_is_refused() {
    for (r, z) in [(2.0, -1.0), (1.0, 1.25)] {
        let mut s = default_plate();
        let e = bore(&mut s, r, z).err().unwrap_or_default();
        assert!(e.contains("don't run through"), "R {r} at z {z}: {e}");
        assert!((exact_volume(&s) - 15000.0).abs() < 1e-9 * 15000.0, "R {r} at z {z}: the plate changed to {}", exact_volume(&s));
    }
}

/// A half roll of radius 50, 40 long, drawn as a surface about the z axis from +x round to -x
/// and converted: its metal lies 48 to 50 from the axis.
fn half_roll() -> Session {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Arc"}));
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [50, 0], "sweep": 180}));
    let curve = arc["created"]["curves"][0].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Arc", "curves": [curve], "distance": "40 mm", "name": "Half", "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate"}));
    let v = PI * (50.0 * 50.0 - 48.0 * 48.0) / 2.0 * 40.0;
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "{} vs {v}", exact_volume(&s));
    s
}

/// A roll's flat has its lines, as a bend's has: along its rulings where it starts and ends, and
/// halfway between, each the roll's length; the DXF draws them on a layer of their own.
#[test]
fn a_rolls_flat_has_lines_where_it_starts_and_ends_and_halfway_between() {
    let mut s = half_roll();
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let lines: Vec<(String, [f64; 2], [f64; 2])> = flat["roll_lines"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| {
            let p = |k: &str| [l[k][0].as_f64().unwrap_or(f64::NAN), l[k][1].as_f64().unwrap_or(f64::NAN)];
            (l["line"].as_str().unwrap_or_default().to_string(), p("start"), p("end"))
        })
        .collect();
    let mut kinds: Vec<&str> = lines.iter().map(|l| l.0.as_str()).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["end", "middle", "start"], "{flat}");
    let length = |l: &(String, [f64; 2], [f64; 2])| (l.2[0] - l.1[0]).hypot(l.2[1] - l.1[1]);
    assert!(lines.iter().all(|l| (length(l) - 40.0).abs() < 1e-6), "{lines:?}");
    // The middle line lies halfway across the roll's flat, which is half a turn round its neutral
    // surface wide. A roll's neutral surface lies at mid-thickness (K 0.5, not the rule's 0.44):
    // 48 + 0.5 · 2 = 49 from the axis, so the flat is π · 49 = 153.938040 wide, the middle line
    // 76.969020 from either end.
    let line = |k: &str| lines.iter().find(|l| l.0 == k).map(|l| Vec2::new(0.5 * (l.1[0] + l.2[0]), 0.5 * (l.1[1] + l.2[1]))).unwrap_or_default();
    let (a, m, b) = (line("start"), line("middle"), line("end"));
    let wide = PI * (48.0 + 0.5 * T);
    assert!((a.dist(b) - wide).abs() < 1e-6 && (a.dist(m) - wide / 2.0).abs() < 1e-6, "{a:?} {m:?} {b:?}");
    // Its row in the report, as a bend has one: inside radius, turn, width and length.
    let row = &flat["roll_table"][0];
    let near = |k: &str, v: f64| row[k].as_f64().is_some_and(|x| (x - v).abs() < 1e-6);
    assert!(flat["roll_table"].as_array().map(Vec::len) == Some(1) && near("radius", 48.0) && near("angle_deg", 180.0), "{flat}");
    assert!(near("width", wide) && near("length", 40.0), "{flat}");
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert_eq!(
        dxf.matches(
            "
ROLL
"
        )
        .count()
            - 1,
        3,
        "the layer and its three lines"
    );
}

/// Simpson's rule for `f` over `a` to `b` in `n` (even) steps.
fn simpson(f: impl Fn(f64) -> f64, a: f64, b: f64, n: usize) -> f64 {
    let h = (b - a) / n as f64;
    let inner: f64 = (1..n).map(|i| f(a + h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 }).sum();
    (f(a) + f(b) + inner) * h / 3.0
}

/// The metal a prism of the roll's parameters `area` (angle x length) holds: 48 to 50 from the
/// axis.
fn roll_prism(area: f64) -> f64 {
    area * (50.0 * 50.0 - 48.0 * 48.0) / 2.0
}

/// A hole drilled square to the roll's axis goes through the metal widest on the inside, where
/// the fibers are closest: the flat loses what lies within the drill's rim on the inside face,
/// in angle and length, and the roll the metal of that, square through.
#[test]
fn a_hole_drilled_through_a_roll_is_cut_as_its_shadow() {
    let mut s = half_roll();
    let v0 = exact_volume(&s);
    let r = 5.0;
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": [0, 40, 20], "axis": "Y", "operation": "cut"}));
    // sin(angle) = (r / 48) sin(phi): the rim's length r cos(phi) either side, at each angle.
    let k = r / 48.0;
    let area = simpson(|phi: f64| 2.0 * r * phi.cos() * k * phi.cos() / (1.0 - (k * phi.sin()).powi(2)).sqrt(), -PI / 2.0, PI / 2.0, 2000);
    let want = v0 - roll_prism(area);
    assert!((exact_volume(&s) - want).abs() < 1e-5 * roll_prism(area), "{} vs {want}", exact_volume(&s));
}

/// A ball through a roll's metal is cut where it turns edge-on to the fibers: at each height
/// its round section seen from the axis, wholly within the metal, so the flat loses twice the
/// angle it spans there, up the ball's height, and the roll the metal of that.
#[test]
fn a_ball_through_a_roll_is_cut_where_it_turns_edge_on() {
    let mut s = half_roll();
    let v0 = exact_volume(&s);
    run(&mut s, "solid.sphere", json!({"radius": 6, "center": [0, 49, 20], "operation": "cut"}));
    // At height 6 sin(phi) from its middle, its section 6 cos(phi) across, 49 from the axis.
    let area = simpson(|phi: f64| 2.0 * (6.0 * phi.cos() / 49.0).asin() * 6.0 * phi.cos(), -PI / 2.0, PI / 2.0, 2000);
    let want = v0 - roll_prism(area);
    assert!((exact_volume(&s) - want).abs() < 1e-5 * roll_prism(area), "{} vs {want}", exact_volume(&s));
}

/// A ball centred on the roll's outside face turns edge-on to the fibers on a curve that touches
/// that face at the ball's top and bottom: there the outline is that curve and nothing else,
/// the angle it spans at each height seen from the axis 50 away.
#[test]
fn a_ball_centred_on_a_rolls_face_is_cut_where_it_turns_edge_on() {
    let mut s = half_roll();
    let v0 = exact_volume(&s);
    run(&mut s, "solid.sphere", json!({"radius": 6, "center": [0, 50, 20], "operation": "cut"}));
    let area = simpson(|phi: f64| 2.0 * (6.0 * phi.cos() / 50.0).asin() * 6.0 * phi.cos(), -PI / 2.0, PI / 2.0, 2000);
    let want = v0 - roll_prism(area);
    assert!((exact_volume(&s) - want).abs() < 1e-5 * roll_prism(area), "{} vs {want}", exact_volume(&s));
}

/// The angle either side of its middle that a round section `s` across, its centre `d` from the
/// axis, spans within the roll's metal (48 to 50 from the axis), seen from the axis: where it
/// turns edge-on to the fibers if that lies in the metal, else where it crosses the face nearer
/// that.
fn spread(s: f64, d: f64) -> f64 {
    if d - s >= 50.0 || d + s <= 48.0 {
        return 0.0;
    }
    let edge_on = (d * d - s * s).sqrt();
    let rho = if edge_on > 50.0 {
        50.0
    } else if edge_on < 48.0 {
        48.0
    } else {
        return (s / d).asin();
    };
    ((d * d + rho * rho - s * s) / (2.0 * d * rho)).clamp(-1.0, 1.0).acos()
}

/// Across the tangency: a ball's centre stepped through the roll's outside face, where its fold
/// comes to touch that face, is cut each time as the closed form says. (A step 1e-4 past the
/// face SMLib's own boolean refuses; 2e-4 and 1e-3 past it are read within 1.5e-5 of the cut,
/// short of this test's 1e-5: the curve through the fold's points guesses its ends' tangents.)
#[test]
fn a_ball_stepped_through_a_rolls_face_is_cut_alike_either_side() {
    for off in [-2e-4, -1e-4, 0.0, 1e-2] {
        let d = 50.0 + off;
        let mut s = half_roll();
        let v0 = exact_volume(&s);
        run(&mut s, "solid.sphere", json!({"radius": 6, "center": [0, d, 20], "operation": "cut"}));
        let area = simpson(|phi: f64| 2.0 * spread(6.0 * phi.cos(), d) * 6.0 * phi.cos(), -PI / 2.0, PI / 2.0, 20000);
        let want = v0 - roll_prism(area);
        assert!((exact_volume(&s) - want).abs() < 1e-5 * roll_prism(area), "{d}: {} vs {want}", exact_volume(&s));
    }
}

/// What a roll can't keep is refused, and the roll stays as it was: a dimple that stops inside
/// the metal; and on a plate, a drill at a slant through its edge that scoops into its bend and
/// flange without going through them.
#[test]
fn shadows_a_sheet_cannot_keep_are_refused_with_the_reason() {
    let mut s = half_roll();
    let v = exact_volume(&s);
    let e = s
        .execute("solid.cylinder", &json!({"radius": 3, "height": 20, "base": [0, 49, 20], "axis": "Y", "operation": "cut"}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("don't run through"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the roll changed");
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v = exact_volume(&s);
    let tilt = 30f64.to_radians();
    let e = s
        .execute("solid.cylinder", &json!({"radius": 5, "height": 40, "base": [50.0, 20.0 * tilt.sin(), -20.0 * tilt.cos()], "axis": [0.0, -tilt.sin(), tilt.cos()], "operation": "cut"}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("leaves a recess") && e.contains("in a bend"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// A plate with a 20 high flange on its edge y = 0, as its sheet keeps it, and its bend's zone in
/// the flat (the plate's chart): where the plate's tangent line starts, the unit vectors along the
/// bend and across it toward the flange, and the zone's width and length.
struct Flanged {
    sheet: solidcraft_doc::SurfaceSheet,
    start: Vec2,
    along: Vec2,
    across: Vec2,
    width: f64,
    length: f64,
}

impl Flanged {
    fn new() -> Flanged {
        let mut s = plate();
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
        let Some(sheet) = s.model.state().surface_sheets.first().cloned() else { panic!("the plate is a sheet") };
        let Ok(dev) = sheet.develop() else { panic!("the sheet lies flat") };
        let Some(z) = dev.zones.first() else { panic!("the sheet has a bend") };
        let (start, along) = (z.near[0], (z.near[1] - z.near[0]).normalized().unwrap_or_default());
        let left = Vec2::new(-along.y, along.x);
        let across = if (z.far[0] - start).dot(left) < 0.0 { -left } else { left };
        Flanged { width: (z.far[0] - start).dot(across), length: z.near[0].dist(z.near[1]), sheet, start, along, across }
    }

    /// The point `a` along the bend from its start and `b` across it from the plate's tangent
    /// line.
    fn at(&self, a: f64, b: f64) -> Vec2 {
        self.start + self.along * a + self.across * b
    }

    fn polygon(&self, pts: &[(f64, f64)]) -> Region2 {
        let pts: Vec<Vec2> = pts.iter().map(|(a, b)| self.at(*a, *b)).collect();
        Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() }
    }

    fn rect(&self, a: [f64; 2], b: [f64; 2]) -> Region2 {
        self.polygon(&[(a[0], b[0]), (a[1], b[0]), (a[1], b[1]), (a[0], b[1])])
    }

    /// The sheet with `cuts` drawn on `panel` built: its volume, and the sheet.
    fn cut_on(&self, panel: usize, cuts: Vec<Region2>) -> solidcraft_doc::Result<(f64, solidcraft_doc::SurfaceSheet)> {
        let mut sheet = self.sheet.clone();
        sheet.sheet.cuts.extend(cuts.into_iter().map(|region| solidcraft_develop::Cut { panel, region }));
        let body = sheet.build()?;
        Ok((solidcraft_kernel::measure_mass(&body).map_or(f64::NAN, |m| m.volume), sheet))
    }

    /// The sheet with `cuts` drawn on the plate, whose chart is the flat's frame.
    fn cut(&self, cuts: Vec<Region2>) -> (f64, solidcraft_doc::SurfaceSheet) {
        match self.cut_on(0, cuts) {
            Ok(out) => out,
            Err(e) => panic!("{e}"),
        }
    }
}

/// A circle of radius `r` round `c`.
fn disc(c: Vec2, r: f64) -> Loop2 {
    Loop2 { segs: vec![Seg2::Arc { center: c, radius: r, start: 0.0, sweep: PI }, Seg2::Arc { center: c, radius: r, start: PI, sweep: PI }] }.ccw()
}

/// What a bend of the test rule (T 2, R 2, K 0.44) keeps per area of its zone in the flat: the
/// zone's neutral width wraps round the bend, its thickness from R to R + T.
fn bent_per_area() -> f64 {
    T * (2.0 + T / 2.0) / (2.0 + 0.44 * T)
}

/// A slot cut across a bend from the plate into the flange leaves two stretches of the bend, each
/// still joining both panels: both bend, and the bend's line stops at the slot. Drawn on the
/// flange in its own chart instead, the slot is the same cut.
#[test]
fn a_slot_across_a_bend_leaves_two_stretches_that_bend() {
    let f = Flanged::new();
    let w = f.width;
    let (v0, _) = f.cut(Vec::new());
    let slot = f.rect([40.0, 60.0], [-3.0, w + 3.0]);
    let (v, sheet) = f.cut(vec![slot.clone()]);
    let want = v0 - 2.0 * 20.0 * 3.0 * T - 20.0 * w * bent_per_area();
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    let lines: Vec<f64> = sheet.bend_infos().iter().map(|b| b.length).collect();
    assert!(lines.len() == 2 && (lines.iter().sum::<f64>() - (f.length - 20.0)).abs() < 1e-6, "{lines:?} of {}", f.length);
    assert!(sheet.bends.iter().all(|b| b.tabs.is_empty()), "no tabs");
    let Ok(dev) = f.sheet.develop() else { panic!("the sheet lies flat") };
    let Some(place) = dev.placements.get(1).copied().flatten() else { panic!("the flange has a place in the flat") };
    match f.cut_on(1, vec![place.inverse().region(&slot)]) {
        Ok((on_flange, _)) => assert!((on_flange - v).abs() < 1e-9 * v, "{on_flange} vs {v}"),
        Err(e) => panic!("{e}"),
    }
}

/// A U cut into a bend from the plate's side frees the strip of the bend inside it from the
/// flange: the strip is a tab, and stays flat with the plate, its volume its flat area through
/// the thickness, while the rest of the bend bends round it. The bend's line stops at the tab.
#[test]
fn a_strip_of_a_bend_held_by_one_panel_stays_flat_with_it_as_a_tab() {
    let f = Flanged::new();
    let (w, (v0, _)) = (f.width, f.cut(Vec::new()));
    let b = 0.6 * w;
    // Its sides 0.3 wide from 1 inside the plate, its bottom 0.3 wide across the bend at b.
    let u = f.polygon(&[(40.0, -1.0), (40.3, -1.0), (40.3, b), (60.0, b), (60.0, -1.0), (60.3, -1.0), (60.3, b + 0.3), (40.0, b + 0.3)]);
    let (v, sheet) = f.cut(vec![u]);
    let whole = 20.3 * (b + 1.3) - 19.7 * (b + 1.0);
    let in_plate = 20.3 - 19.7;
    let tab = 19.7 * b;
    let want = v0 - in_plate * T - (whole - in_plate) * bent_per_area() - tab * bent_per_area() + tab * T;
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want} (bent, it would be {})", want - tab * (T - bent_per_area()));
    assert!(sheet.bends.first().is_some_and(|l| l.tabs.len() == 1), "one tab");
    let lines: Vec<f64> = sheet.bend_infos().iter().map(|b| b.length).collect();
    assert!(lines.len() == 2 && (lines.iter().sum::<f64>() - (f.length - 20.3)).abs() < 1e-6, "{lines:?} of {}", f.length);
}

/// A hole across the plate's tangent line is cut from the plate and from the bend, each its
/// share of the circle; a hole inside the bend bends with it.
#[test]
fn a_hole_across_a_tangent_line_is_cut_from_the_plate_and_the_bend() {
    let f = Flanged::new();
    let (w, (v0, _)) = (f.width, f.cut(Vec::new()));
    // Its center 1 into the plate: the cap past the tangent line lies in the bend.
    let (r, d): (f64, f64) = (2.5, 1.0);
    let cap = r * r * (d / r).acos() - d * (r * r - d * d).sqrt();
    let across = Region2 { outer: disc(f.at(70.0, -d), r), holes: Vec::new() };
    let inside = Region2 { outer: disc(f.at(20.0, w / 2.0), 1.0), holes: Vec::new() };
    let (v, _) = f.cut(vec![across, inside]);
    let want = v0 - (PI * r * r - cap) * T - cap * bent_per_area() - PI * bent_per_area();
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
}

/// A cut that takes a whole bend, 1 mm into the plate and the flange beside it, cuts the sheet in
/// two there: the plate and the flange each lose a strip `length` × 1 and are pieces of their own,
/// each where the bend held it. A ring that leaves an island of the bend joined to neither panel
/// is refused: nothing says where it lies.
#[test]
fn a_cut_that_takes_a_whole_bend_leaves_two_pieces_and_an_island_of_a_bend_is_refused() {
    let f = Flanged::new();
    let (w, (v0, _)) = (f.width, f.cut(Vec::new()));
    let (v, sheet) = f.cut(vec![f.rect([-5.0, f.length + 5.0], [-1.0, w + 1.0])]);
    let want = v0 - 2.0 * f.length * T - f.length * w * bent_per_area();
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want}");
    assert_eq!(sheet.regions.len(), 2, "two pieces");
    let refused = |cuts: Vec<Region2>| f.cut_on(0, cuts).err().map(|e| e.to_string()).unwrap_or_default();
    let c = f.at(50.0, w / 2.0);
    let e = refused(vec![Region2 { outer: disc(c, 2.0), holes: vec![disc(c, 1.0).reversed()] }]);
    assert!(e.contains("joined to neither"), "{e}");
}

/// A 100 x 60 plate of 2 mm sheet with a 30 high flange on its edge y = 0, bent R 10 (K 0.44):
/// the bend's axis runs along x at y = z = 12, its metal 10 to 12 from it.
fn wide_bend() -> Session {
    let mut s = session();
    rule(&mut s, "Wide", T, 0.44, 10.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": T, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, T]}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 30}));
    s
}

/// A drill through the middle of a bend, square to it, is cut from the bend's flat zone as its
/// shadow: every fiber its round meets, so that each section across the drill loses the angle
/// within which the inside of the bend comes nearer its axis than its radius.
#[test]
fn a_drill_through_a_bend_is_cut_as_its_shadow() {
    let mut s = wide_bend();
    let v0 = exact_volume(&s);
    let (r, inside) = (2.0, 10.0);
    let d = std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 20, "base": [50, 12, 12], "axis": [0, -d, -d], "operation": "cut"}));
    let removed = simpson(|x: f64| ((r * r - x * x).max(0.0).sqrt() / inside).asin(), -r, r, 20000) * T * (2.0 * inside + T);
    let want = v0 - removed;
    assert!((exact_volume(&s) - want).abs() < 1e-5 * removed, "{} vs {want}", exact_volume(&s));
}

/// A hole drilled square through the plate beside its bend runs on into the bend: one outline
/// across the tangent line, square through the plate where the drill is, and in the bend every
/// fiber the drill meets.
#[test]
fn a_hole_through_a_plate_that_runs_into_its_bend_is_cut_from_both() {
    let mut s = wide_bend();
    let v0 = exact_volume(&s);
    // Its center 1 into the plate from the tangent line y = 12.
    let (r, d, inside): (f64, f64, f64) = (3.0, 1.0, 10.0);
    run(&mut s, "solid.cylinder", json!({"radius": r, "height": 30, "base": [50, 12.0 + d, -5], "axis": "Z", "operation": "cut"}));
    let cap = r * r * (d / r).acos() - d * (r * r - d * d).sqrt();
    // In the bend, the fiber turned phi meets the drill where its inside end comes within the
    // drill's half chord s of its center: 10 sin phi <= s - 1.
    let reach = (r * r - d * d).sqrt();
    let bend =
        simpson(|x: f64| (((r * r - x * x).max(0.0).sqrt() - d) / inside).clamp(0.0, 1.0).asin(), -reach, reach, 20000) * T * (2.0 * inside + T)
            / 2.0;
    let removed = (PI * r * r - cap) * T + bend;
    let want = v0 - removed;
    assert!((exact_volume(&s) - want).abs() < 1e-5 * removed, "{} vs {want}", exact_volume(&s));
}

/// A drill that stops inside a bend is refused, and the sheet stays as it was.
#[test]
fn a_drill_that_stops_inside_a_bend_is_refused() {
    let mut s = wide_bend();
    let v = exact_volume(&s);
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let e = s
        .execute(
            "solid.cylinder",
            &json!({"radius": 2, "height": 9, "base": [50.0, 12.0 - 20.0 * d, 12.0 - 20.0 * d], "axis": [0, d, d], "operation": "cut"}),
        )
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("don't run through"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// A slot cut through the flat across a bend while the sheet is unfolded is a cut of the sheet's,
/// as if drawn on the flat: folded again, both stretches of the bend bend, as for the same slot
/// cut folded.
#[test]
fn a_slot_cut_across_a_bend_in_the_flat_folds_with_the_sheet() {
    let f = Flanged::new();
    let (v0, _) = f.cut(Vec::new());
    let w = f.width;
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    // The slot's corners in space: the flat lies in the plane of the plate's face.
    let Some(place) = f.sheet.places.first().copied().flatten() else { panic!("the plate has a place") };
    let corners: Vec<Vec3> = [(40.0, -3.0), (60.0, -3.0), (60.0, w + 3.0), (40.0, w + 3.0)]
        .iter()
        .map(|(a, b)| {
            let p = f.at(*a, *b);
            place.point(Vec3::new(p.x, p.y, 0.0))
        })
        .collect();
    let (lo, hi) = corners.iter().fold(
        (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY)),
        |(lo, hi), p| (lo.min(*p), hi.max(*p)),
    );
    assert!((hi.x - lo.x - 20.0).abs() < 1e-9 || (hi.y - lo.y - 20.0).abs() < 1e-9, "the flat runs along x or y: {lo:?} {hi:?}");
    run(&mut s, "solid.box", json!({"corner": [lo.x, lo.y, -10], "length": hi.x - lo.x, "width": hi.y - lo.y, "height": 20, "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    let want = v0 - 2.0 * 20.0 * 3.0 * T - 20.0 * w * bent_per_area();
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A U cut into a bend while the sheet is unfolded frees the strip inside it as a tab, as the
/// same U drawn on the flat does: folded again, the sheet weighs the same. Unfolded, the tab lay
/// flat before the cut as after it, so nothing of its weight changes there.
#[test]
fn a_tab_cut_while_unfolded_is_the_tab_the_flat_makes() {
    let f = Flanged::new();
    let b = 0.6 * f.width;
    let u = [(40.0, -1.0), (40.3, -1.0), (40.3, b), (60.0, b), (60.0, -1.0), (60.3, -1.0), (60.3, b + 0.3), (40.0, b + 0.3)];
    let (want, _) = f.cut(vec![f.polygon(&u)]);
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    // The U's corners in space: the flat lies in the plane of the plate's face.
    let Some(place) = f.sheet.places.first().copied().flatten() else { panic!("the plate has a place") };
    let mut points: Vec<[f64; 2]> = u
        .iter()
        .map(|(a, b)| {
            let p = place.point(Vec3::new(f.at(*a, *b).x, f.at(*a, *b).y, 0.0));
            [p.x, p.y]
        })
        .collect();
    points.push(points[0]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": -5, "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": points}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "U", "distance": 20, "operation": "cut", "direction": "positive"}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A notch 20 along the bend from its end: from 3 into the plate to 3 into the flange, and on
/// past the flat's edge. Its box in space, the flat lying in the plane of the plate's face.
fn edge_notch(f: &Flanged) -> (Vec3, Vec3) {
    let Some(place) = f.sheet.places.first().copied().flatten() else { panic!("the plate has a place") };
    [(-10.0, -3.0), (20.0, -3.0), (20.0, f.width + 3.0), (-10.0, f.width + 3.0)]
        .iter()
        .map(|(a, b)| place.point(Vec3::new(f.at(*a, *b).x, f.at(*a, *b).y, 0.0)))
        .fold(
            (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY)),
            |(lo, hi), p| (lo.min(p), hi.max(p)),
        )
}

/// A notch cut across a bend from the flat's edge while the sheet is unfolded is a cut of the
/// sheet's: folded again, the sheet weighs what it does with the same notch drawn on its flat,
/// less what the notch takes from the plate, the bend and the flange.
#[test]
fn a_notch_cut_across_a_bend_from_the_flats_edge_folds_with_the_sheet() {
    let f = Flanged::new();
    let w = f.width;
    let (v0, _) = f.cut(Vec::new());
    let want = v0 - 2.0 * 20.0 * 3.0 * T - 20.0 * w * bent_per_area();
    let (drawn, _) = f.cut(vec![f.rect([-10.0, 20.0], [-3.0, w + 3.0])]);
    assert!((drawn - want).abs() < 1e-6 * want, "drawn on the flat: {drawn} vs {want}");
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    let (lo, hi) = edge_notch(&f);
    run(&mut s, "solid.box", json!({"corner": [lo.x, lo.y, -10], "length": hi.x - lo.x, "width": hi.y - lo.y, "height": 20, "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
}

/// A fold beside a flange whose bend a notch took away, cut while the sheet was unfolded, is
/// made: its line, run on, meets the bend's line only where the notch took the bend (#17543).
/// The sheet weighs what it does with the same notch drawn on its flat.
#[test]
fn a_fold_whose_line_meets_a_bend_only_where_a_notch_took_it_is_made() {
    let base = |outline: Value| {
        let mut s = session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Flat"}));
        run(&mut s, "sheet.fold", json!({"points": [[0, 20, 2.5], [100, 20, 2.5]], "angle": "90 deg", "fixed": [40, 70, 2.5]}));
        s
    };
    // The second fold, along x = 85: its line, run on, meets the first bend at (85, 20).
    let fold = json!({"points": [[85, 40, 2.5], [85, 100, 2.5]], "angle": "90 deg", "fixed": [40, 70, 2.5]});
    let mut drawn = base(json!([[0, 0], [70, 0], [70, 30], [100, 30], [100, 100], [0, 100]]));
    run(&mut drawn, "sheet.fold", fold.clone());
    let want = volume(&mut drawn);
    let mut cut = base(json!([[0, 0], [100, 0], [100, 100], [0, 100]]));
    run(&mut cut, "sheet.unfold", json!({}));
    run(&mut cut, "solid.box", json!({"corner": [70, -1, -1], "length": 31, "width": 31, "height": 6, "operation": "cut"}));
    run(&mut cut, "sheet.refold", json!({}));
    run(&mut cut, "sheet.fold", fold);
    let v = volume(&mut cut);
    assert!((v - want).abs() < 1e-6 * want, "{v} vs {want} with the notch drawn");
}

/// What such a cut from the flat's edge can't be is refused, and the sheet stays as it was: a
/// drill at a slant through the bend's end, its walls leaning, and the notch stopping 1 inside
/// the thickness, cut by a box or by Combine.
#[test]
fn a_cut_across_a_bend_from_the_flats_edge_at_a_slant_or_short_of_through_is_refused() {
    let f = Flanged::new();
    let Some(place) = f.sheet.places.first().copied().flatten() else { panic!("the plate has a place") };
    // Ø6 across the bend's zone (about 4.5 wide), 1 in from its end, leaning 30° along the bend.
    let c = place.point(Vec3::new(f.at(1.0, f.width / 2.0).x, f.at(1.0, f.width / 2.0).y, 0.0));
    let tilt = 30f64.to_radians();
    let along = place.vector(Vec3::new(f.along.x, f.along.y, 0.0));
    let axis = Vec3::new(0.0, 0.0, tilt.cos()) + along * tilt.sin();
    let base = c - axis * 10.0;
    let drill = json!({"radius": 3, "height": 20, "base": [base.x, base.y, base.z], "axis": [axis.x, axis.y, axis.z], "operation": "cut"});
    let (lo, hi) = edge_notch(&f);
    let pocket = json!({"corner": [lo.x, lo.y, T - 1.0], "length": hi.x - lo.x, "width": hi.y - lo.y, "height": 5, "operation": "cut"});
    let cases: [(&str, &str, Value, fn(&str) -> bool); 2] = [
        ("at a slant", "solid.cylinder", drill, |e| e.contains("reaches the edge of") && e.contains("at a slant")),
        ("short of through", "solid.box", pocket, |e| e.contains("reaches a bend or a seam")),
    ];
    for (what, cmd, p, refused) in cases {
        let mut s = plate();
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
        run(&mut s, "sheet.unfold", json!({}));
        let v = exact_volume(&s);
        let e = s.execute(cmd, &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused(&e), "{what}: {e}");
        assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "{what}: the sheet changed");
    }
    // The same notch as a body of its own, cut from the sheet by Combine, takes material away as
    // the box cut does: refused alike, not kept on the body with a warning.
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.unfold", json!({}));
    let v = exact_volume(&s);
    let (size, corner) = ([hi.x - lo.x, hi.y - lo.y, 5.0], [lo.x, lo.y, T - 1.0]);
    let notch = json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": "Notch", "operation": "new"});
    run(&mut s, "solid.box", notch);
    let combine = json!({"target": "Plate", "tools": ["Notch"], "operation": "cut"});
    let e = s.execute("solid.combine", &combine).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("reaches a bend or a seam"), "combine: {e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "combine: the sheet changed");
}

/// What a cut takes from a sheet doesn't depend on the cuts before it, their order, or whether
/// the sheet was folded or laid out flat when each was made. On the R 10 bend: two slots through
/// the bend from the plate into the flange (their ends on the same planes), a drill through the
/// bend, a hole that runs into it, one at a slant and one square through the plate. In any order,
/// and with the slots cut on the flat, the sheet loses what each cut takes from it alone.
#[test]
fn cuts_take_what_each_takes_alone_in_any_order_folded_or_flat() {
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let tilt = 30f64.to_radians();
    let axis = [tilt.sin(), 0.0, tilt.cos()];
    // Through the plate to y = 20, the bend's quarter (its axis at y = z = 12) and the flange
    // to z = 20.
    let slot = |x: f64| ("solid.box", json!({"corner": [x, -10, -10], "length": 4, "width": 30, "height": 30, "operation": "cut"}));
    let cuts: Vec<(&str, Value)> = vec![
        slot(10.0),
        slot(30.0),
        ("solid.cylinder", json!({"radius": 2, "height": 20, "base": [50, 12, 12], "axis": [0, -d, -d], "operation": "cut"})),
        ("solid.cylinder", json!({"radius": 3, "height": 30, "base": [70, 13, -5], "axis": "Z", "operation": "cut"})),
        (
            "solid.cylinder",
            json!({"radius": 4, "height": 20, "base": [60.0 - 10.0 * axis[0], 40, 1.0 - 10.0 * axis[2]], "axis": axis, "operation": "cut"}),
        ),
        ("solid.cylinder", json!({"radius": 3, "height": 10, "base": [85, 45, -5], "axis": "Z", "operation": "cut"})),
    ];
    let v0 = exact_volume(&wide_bend());
    let alone: Vec<f64> = cuts
        .iter()
        .map(|(c, p)| {
            let mut s = wide_bend();
            run(&mut s, c, p.clone());
            v0 - exact_volume(&s)
        })
        .collect();
    let want = v0 - alone.iter().sum::<f64>();
    let check = |s: &Session, what: &str| assert!((exact_volume(s) - want).abs() < 1e-6 * want, "{what}: {} vs {want}", exact_volume(s));
    for order in [[0, 1, 2, 3, 4, 5], [5, 4, 3, 2, 1, 0], [2, 0, 4, 1, 5, 3], [3, 5, 1, 4, 0, 2]] {
        let mut s = wide_bend();
        for k in order {
            run(&mut s, cuts[k].0, cuts[k].1.clone());
        }
        check(&s, &format!("folded, in the order {order:?}"));
    }
    // The slots cut on the flat: the plate's tangent line lies along y = 12 there, and the flange
    // starts the bend's allowance short of it.
    let allowance = (10.0 + 0.44 * T) * std::f64::consts::FRAC_PI_2;
    let flat_slot =
        |x: f64| json!({"corner": [x, 12.0 - allowance - 8.0, -10], "length": 4, "width": allowance + 16.0, "height": 20, "operation": "cut"});
    for slots_first in [true, false] {
        let mut s = wide_bend();
        let rest = |s: &mut Session| {
            for (c, p) in &cuts[2..] {
                run(s, c, p.clone());
            }
        };
        if !slots_first {
            rest(&mut s);
        }
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut s, "solid.box", flat_slot(30.0));
        run(&mut s, "solid.box", flat_slot(10.0));
        run(&mut s, "sheet.refold", json!({}));
        if slots_first {
            rest(&mut s);
        }
        check(&s, &format!("slots cut on the flat {}", if slots_first { "first" } else { "last" }));
    }
}

/// On the flat, a hole across the plate's tangent line, then one inside the bend's zone. The
/// first is cut as the circle it is on both sides of the line, and the sheet built after it still
/// shows each panel both its faces, so the second is read too: refolded, the sheet loses what each
/// takes on the flat alone.
#[test]
fn a_hole_inside_a_bend_on_the_flat_after_one_across_its_tangent_line() {
    let hole = |r: f64, x: f64, y: f64| json!({"radius": r, "height": 30, "base": [x, y, -10], "axis": "Z", "operation": "cut"});
    let holes = [hole(3.042, 87.84, 10.926), hole(3.783, 69.982, 5.788)];
    let flat = |holes: &[Value]| {
        let mut s = wide_bend();
        run(&mut s, "sheet.unfold", json!({}));
        for h in holes {
            run(&mut s, "solid.cylinder", h.clone());
        }
        run(&mut s, "sheet.refold", json!({}));
        exact_volume(&s)
    };
    let v0 = exact_volume(&wide_bend());
    let want = v0 - (v0 - flat(&holes[..1])) - (v0 - flat(&holes[1..]));
    let got = flat(&holes);
    assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
}

/// The flat pattern's outlines' area, its cut-outs not taken off, and how many cut-outs it has.
fn flat_outline(s: &mut Session) -> (f64, usize) {
    let f = flat(s);
    let area = |l: &Value| {
        let pts: Vec<(f64, f64)> =
            l.as_array().into_iter().flatten().map(|p| (p[0].as_f64().unwrap_or(f64::NAN), p[1].as_f64().unwrap_or(f64::NAN))).collect();
        pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.0
    };
    (f["outline"].as_array().map_or(0.0, |o| o.iter().map(area).sum()), f["cutouts"].as_array().map_or(0, Vec::len))
}

/// A 120 x 80 base (T 1, R 1, K 0.44, the rule's gap `gap`) with walls 35 high on its front
/// (y = 0) and right (x = 120) edges, made by one flange feature, so that the gap closes their
/// corner.
fn corner_sheet(gap: f64) -> Session {
    let mut s = session();
    rule(&mut s, "Corner", 1.0, 0.44, 1.0, gap);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [120, 80]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"edges": [[60, 0, 1], [120, 40, 1]], "height": 35}));
    s
}

/// What `corner_sheet` holds, by hand (T 1, R 1), and how far short of the base's far edge each
/// wall ends. The base lies at z 0..1; each wall's bend turns 90° round an axis R + T = 2 in from
/// the base's edge and 2 up, so the base keeps 118 x 78 (x 0..118, y 2..80) and each bend is a
/// quarter annulus of radii 1 and 2, (π/4)(2² − 1²) = 3π/4 mm² across, 118 long on the front and
/// 78 on the right. Each wall stands 33 high, z 2..35. The walls' inside faces are y = 1 and
/// x = 119; the gap g lies between their inside corners, across the corner's 45° line, each set
/// back g/√2 from the other's inside face: the front wall runs x 0..119 − g/√2 and the right wall
/// y 1 + g/√2..80, each c = T + g/√2 short of the base's far edge (as `tray_volume` has it). At
/// g 0.25, c = 1.1767767 and the sheet holds 9204 + 33 · 197.6464466 + 147π = 16188.1469 mm³.
fn corner_volume(gap: f64) -> (f64, f64) {
    let t = 1.0;
    let c = t + gap / SQRT_2;
    (t * (118.0 * 78.0 + 33.0 * ((120.0 - c) + (80.0 - c))) + 0.75 * PI * (118.0 + 78.0), c)
}

/// The area of the sheet's panels' own outlines, in their charts, and how many cuts of its own the
/// sheet keeps.
fn panel_outlines(s: &Session) -> (f64, usize) {
    let Some(sk) = s.model.state().surface_sheets.first().cloned() else { panic!("the plate is a sheet") };
    (sk.sheet.panels.iter().map(|p| p.region.area()).sum(), sk.sheet.cuts.len())
}

/// The corner sheet (see `corner_sheet`) with a rectangle on the XZ plane from (70, `z0`) to
/// (119, `z1`) cut 3 either side of it, through the front wall up to the right wall's inside
/// face: past the front wall's end. The folded sheet loses what the front wall had of the
/// rectangle, and its flat loses that from its outline, a notch open at the wall's end, with no
/// new cut-out. The front wall's own outline runs to the rip's line at x = 119, where the walls'
/// inside faces meet, past its material (the rip's lap, g/√2 wide, which the rip cuts back): it
/// loses the rectangle as drawn, x 70..119 by z z0 up to the wall's top (35) at most, and the
/// sheet keeps no cut of its own for it.
fn cut_past_a_walls_end(gap: f64, z0: f64, z1: f64) {
    let mut s = corner_sheet(gap);
    let t = 1.0;
    let (whole, c) = corner_volume(gap);
    let v0 = exact_volume(&s);
    assert!((v0 - whole).abs() < 1e-6 * whole, "gap {gap}: {v0} vs {whole}");
    let (outline0, cutouts0) = flat_outline(&mut s);
    let (panels0, cuts0) = panel_outlines(&s);
    run(&mut s, "sketch.create", json!({"name": "Cut", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [70.0, z0], "p1": [119, z1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 6, "direction": "symmetric", "operation": "cut"}));
    // The box x 70..119, y −3..3, z z0..z1 takes, of the sheet, the front wall's material (y 0..1)
    // over x 70..120 − c, to the wall's end, and z z0 up to the wall's top (35) at most: T times
    // that. Nothing else: the right wall lies at x 119..120, where the box ends, and the base and
    // the bends below z = 2.
    let notch = (120.0 - c - 70.0) * (z1.min(35.0) - z0);
    let want = whole - t * notch;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "gap {gap}, z {z0}..{z1}: {} vs {want}", exact_volume(&s));
    // The front wall's flat part lies in the flat as it is, so the flat's outline loses the notch,
    // open at the wall's end; a window below the top is no cut-out.
    let (outline, cutouts) = flat_outline(&mut s);
    assert_eq!(cutouts, cutouts0, "gap {gap}, z {z0}..{z1}: no new cut-out");
    assert!((outline0 - outline - notch).abs() < 1e-6 * outline0, "gap {gap}, z {z0}..{z1}: the outline lost {} of {notch}", outline0 - outline);
    let (panels, cuts) = panel_outlines(&s);
    let drawn = (119.0 - 70.0) * (z1.min(35.0) - z0);
    assert!((panels0 - panels - drawn).abs() < 1e-9 * panels0, "gap {gap}, z {z0}..{z1}: the panels lost {} of {drawn}", panels0 - panels);
    assert_eq!(cuts, cuts0, "gap {gap}, z {z0}..{z1}: no cut of the sheet's");
}

/// A notch down through a wall's top, from x 70 to the next wall's inside face, past the wall's
/// end where one flange feature closed their corner with the rule's gap: the wall loses it to its
/// end. At gaps 0.25 and 0.4 its reading failed in the kernel ("SMLib failed (status 1001)").
/// By hand (see `corner_volume`), z 15..35: at g 0.25, c = 1.1767767, the sheet holds
/// 9204 + 33 · 197.6464466 + 147π = 16188.1469 and the notch is 48.8232233 x 20 = 976.4645,
/// leaving 15211.6824 mm³; at g 0.4, c = 1.2828427, 16181.1465 less 48.7171573 x 20 = 974.3431,
/// 15206.8034 mm³.
#[test]
fn a_notch_past_a_walls_end_at_a_closed_corner_takes_it_to_the_end() {
    for gap in [0.25, 0.4] {
        cut_past_a_walls_end(gap, 15.0, 40.0);
    }
}

/// A window through a wall below its top, from x 70 to the next wall's inside face, past the
/// wall's end where one flange feature closed their corner with the rule's gap: a notch open at
/// the wall's end, not a hole. It failed at every gap ("a cut-out of the flat lost its piece").
/// By hand (see `corner_volume`), z 12..25: at g 0.25, 16188.1469 less 48.8232233 x 13 =
/// 634.7019, 15553.4450 mm³; at g 0.8, c = 1.5656854, 9204 + 33 · 196.8686292 + 147π =
/// 16162.4789 less 48.4343146 x 13 = 629.6461, 15532.8328 mm³.
#[test]
fn a_window_past_a_walls_end_at_a_closed_corner_is_a_notch_open_at_the_end() {
    for gap in [0.25, 0.8] {
        cut_past_a_walls_end(gap, 12.0, 25.0);
    }
}

/// The sheet's flat as the sheet keeps it, exactly (its curves, not points along them): its
/// material's area, its outlines' area and how many cut-outs it has; and how many cuts of its own
/// the sheet keeps, and how many holes its panels' outlines have.
fn flat_exact(s: &Session) -> (f64, f64, usize, usize, usize) {
    let Some(sk) = s.model.state().surface_sheets.first().cloned() else { panic!("the plate is a sheet") };
    let material: f64 = sk.regions.iter().map(|r| r.area()).sum();
    let outlines: f64 = sk.regions.iter().map(|r| r.outer.signed_area().abs()).sum();
    let cutouts: usize = sk.regions.iter().map(|r| r.holes.len()).sum();
    (material, outlines, cutouts, sk.sheet.cuts.len(), sk.sheet.panels.iter().map(|p| p.region.holes.len()).sum())
}

/// The corner sheet at the rule's gap 0.25 (see `corner_sheet`) with a round hole of radius 4
/// drilled square through its front wall (y −3..3), its center 20 up and `inset` in from the
/// wall's end at x = 119 − g/√2: the sheet's volume after it, and its flat before and after it
/// (see `flat_exact`). By hand, either way: the hole lies all in the wall's flat part (x within
/// 4 + `inset` of its end, z 16..24), so the sheet loses the disc, 16π = 50.2655 mm² through T 1,
/// and holds 16188.1469 − 50.2655 = 16137.8813 mm³ (see `corner_volume`), and the flat's material
/// loses 16π.
fn round_hole_by_a_walls_end(inset: f64) -> (f64, (f64, f64, usize, usize, usize), (f64, f64, usize, usize, usize)) {
    let gap = 0.25;
    let mut s = corner_sheet(gap);
    let before = flat_exact(&s);
    let x = 119.0 - gap / SQRT_2 - inset;
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 6, "base": [x, -3, 20], "axis": "Y", "operation": "cut"}));
    let (whole, _) = corner_volume(gap);
    let (v, want) = (exact_volume(&s), whole - 16.0 * PI);
    assert!((v - want).abs() < 1e-6 * want, "inset {inset}: {v} vs {want}");
    let after = flat_exact(&s);
    let lost = before.0 - after.0;
    assert!((lost - 16.0 * PI).abs() < 1e-6 * before.0, "inset {inset}: the flat's material lost {lost} of {}", 16.0 * PI);
    (v, before, after)
}

/// A round hole of radius 4 through a wall, its center 4 in from the wall's end where one flange
/// feature closed the corner with the rule's gap 0.25: it touches the end, the edge the rip left,
/// at one point only, so nothing of it runs on across the rip's lap, and it is a hole of the
/// wall's own outline (by hand, see `round_hole_by_a_walls_end`). Once the rip cuts the wall
/// back, the flat's outline takes it in at that point, or keeps it as a cut-out touching it
/// there: either way the material loses 16π.
#[test]
fn a_round_hole_touching_a_walls_end_at_a_closed_corner_stays_a_hole_of_the_wall() {
    let (_, before, after) = round_hole_by_a_walls_end(4.0);
    assert_eq!((after.3, after.4), (before.3, before.4 + 1), "a hole of the wall, not a cut of the sheet's");
    let into_outline = (before.1 - after.1 - 16.0 * PI).abs() < 1e-6 * before.1 && after.2 == before.2;
    let cut_out = (before.1 - after.1).abs() < 1e-6 * before.1 && after.2 == before.2 + 1;
    assert!(into_outline || cut_out, "the outline lost {} of {}, with {} cut-outs from {}", before.1 - after.1, 16.0 * PI, after.2, before.2);
}

/// The same hole 0.01 farther in, its center 4.01 from the wall's end: clear of it by 0.01, real
/// metal, it is a hole of the wall's own outline, as any hole clear inside a panel (by hand, see
/// `round_hole_by_a_walls_end`). The flat keeps its outline and has one more cut-out.
#[test]
fn a_round_hole_just_short_of_a_walls_end_at_a_closed_corner_is_a_hole_of_the_wall() {
    let (_, before, after) = round_hole_by_a_walls_end(4.01);
    assert_eq!((after.3, after.4), (before.3, before.4 + 1), "a hole of the wall, not a cut of the sheet's");
    assert!((before.1 - after.1).abs() < 1e-9 * before.1, "the outline changed by {}", before.1 - after.1);
    assert_eq!(after.2, before.2 + 1, "one more cut-out");
}

/// A U channel of 3 mm steel bent R5.25 from a contour run 440 along z, with four
/// blade holes D4.5 drilled through its top web where the web runs into its bend: each hole
/// crosses the line where the flat web turns tangent into the round. The crossing points sit on
/// two faces that touch along that line, and moving them to the three faces' common point
/// slid them 3e-6 along it, so the holes' rims no longer met and the cut was refused ("a loop
/// not closed"). Through the flat web a hole takes π r² T; where it reaches over the bend its
/// path from the outer round to the inner one is longer than T, never longer than the 5 mm
/// drill: in all, more than 4 π r² · 3 and less than 4 π r² · 5.
#[test]
fn blade_holes_across_a_webs_tangent_line_into_its_bend_go_through() {
    let mut s = session();
    rule(&mut s, "SM", 3.0, 0.4, 5.25, 3.0);
    let section = json!({"origin": [0, 0, 220], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    run(&mut s, "sketch.create", json!({"plane": section, "name": "Section"}));
    let u = [[3660.0, 1180.0], [3660.0, 1230.25], [3690.0, 1230.25], [3690.0, 1200.0]];
    run(&mut s, "sketch.line", json!({"points": u, "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.finish", json!({}));
    let contour = json!({"type": "contour", "sketch": "Section", "curves": ["l1", "l2", "l3"], "distance": 440, "reverse": true, "body_name": "SM1"});
    run(&mut s, "sheet.flange", contour);
    let volume =
        |s: &Session| s.model.state().bodies.first().map_or(f64::NAN, |b| solidcraft_kernel::measure_mass(&b.body).map_or(f64::NAN, |m| m.volume));
    let v0 = volume(&s);
    let across = json!({"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]});
    run(&mut s, "sketch.create", json!({"plane": across, "name": "Blades"}));
    for z in [-200.0, -100.0, 100.0, 200.0] {
        run(&mut s, "sketch.circle.center", json!({"center": [z, 3682.0], "radius": 2.25}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Blades", "start_offset": 1226.25, "distance": 5, "direction": "positive", "operation": "cut"}));
    assert_eq!(s.model.state().bodies.len(), 1);
    let (taken, disc) = (v0 - volume(&s), PI * 2.25 * 2.25);
    assert!(taken > 4.0 * disc * 3.0 && taken < 4.0 * disc * 5.0, "{v0} took {taken}");
}

/// #1095: a 100 x 60 base flange on XY (T 2, R 2, K 0.5) with a 20 high flange on its edge
/// y = 60, unfolded, and a triangle cut through the flat whose corner lies on the flat's edge
/// x = 0 at the middle of the bend's zone: it touches the sheet's outline at that point only, so
/// it bounds the material with the outline there, never a hole clear inside it. It failed at the
/// cut ("a cut-out of the flat lost its piece"). By hand: the bend's setback is R + T = 4, so the
/// base keeps x 0..100, y 0..56 and the flange its 20 less 4, 16; the zone is the allowance
/// (π/2)(R + K T) = 3π/2 = 4.7123890 wide, y 56..60.7123890, its middle at y = 56 + 3π/4 =
/// 58.3561945. The flat holds 100 · (56 + 3π/2 + 16) = 7200 + 150π = 7671.2389 mm². The triangle
/// (0, yc), (3, yc − 1), (3, yc + 1) is 2 across and 3 deep, 3 mm², all in the zone (x 0..3,
/// y yc ± 1); the flat keeps 7668.2389 mm². At K 0.5 a bend keeps what its zone does flat: across
/// it, (π/4)((R + T)² − R²) = 3π = T · 3π/2 mm², and so does what is cut from it. Flat or folded,
/// the sheet holds T times its flat, 2 · 7668.2389 = 15336.4778 mm³.
#[test]
fn a_cut_out_with_a_corner_on_the_sheets_edge_at_a_bend_folds_with_the_sheet() {
    let mut s = session();
    rule(&mut s, "Rule", T, 0.5, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base", "body_name": "Plate"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 60, T]], "height": 20, "angle": 90}));
    run(&mut s, "sheet.unfold", json!({}));
    let whole = 7200.0 + 150.0 * PI;
    let check = |s: &Session, want: f64, what: &str| {
        let (v, area) = (exact_volume(s), flat_exact(s).0);
        assert!((area - want).abs() < 1e-6 * want, "{what}: the flat holds {area} of {want}");
        assert!((v - T * want).abs() < 1e-6 * T * want, "{what}: {v} vs {}", T * want);
    };
    check(&s, whole, "unfolded");
    let yc = 56.0 + 0.75 * PI;
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cutout"}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, yc], [3.0, yc - 1.0], [3.0, yc + 1.0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cutout", "through_all": true, "direction": "symmetric", "operation": "cut"}));
    check(&s, whole - 3.0, "cut on the flat");
    run(&mut s, "sheet.refold", json!({}));
    check(&s, whole - 3.0, "folded again");
}

/// What `sheet.hardware` refused with, and that it left the design as it was.
fn hardware_refused(s: &mut Session, p: Value) -> String {
    let before = s.doc.to_json();
    let e = s.execute("sheet.hardware", &p).expect_err(&format!("{p} should be refused")).to_string();
    assert_eq!(s.doc.to_json(), before, "{p}: refused, the design stays as it was");
    e
}

/// #17752: a nut's mounting hole is a plain through hole of the table's size (M3: 4.25), a cut-out
/// of the flat that the folded part, the flat pattern and the DXF all carry; the hole records the
/// hardware (kind, thread, part), and is no tapped hole.
#[test]
fn press_in_hardware_cuts_its_mounting_hole_and_records_the_hardware() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v0 = exact_volume(&s);
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 30, T], "name": "Nut"}));
    assert_eq!(reply["hardware"]["part"], "nut.m3");
    assert_eq!(reply["hardware"]["kind"], "nut");
    assert_eq!(reply["hardware"]["hole_diameter"].as_f64(), Some(4.25));
    assert_eq!(reply["hardware"]["min_edge_distance"].as_f64(), Some(4.8));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 2.125).abs() < 1e-9, "{circles:?}");
    let want = v0 - PI * 2.125 * 2.125 * T;
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or("").to_string();
    assert!(dxf.contains("CIRCLE") || dxf.contains("ARC"), "the hole is in the DXF");
    // The record: the hole has no thread of its own.
    let id = reply["feature"].as_u64().unwrap();
    let Some(solidcraft_doc::FeatureKind::Hole { hardware: Some(h), thread, diameter, .. }) = s.doc.feature(id).map(|f| f.kind.clone()) else {
        panic!("not a hardware hole");
    };
    assert_eq!((h.thread.as_str(), h.part.as_str(), h.length.is_none()), ("M3", "nut.m3", true));
    assert!(thread.is_none() && diameter.as_str().starts_with("4.25"), "{thread:?} {diameter:?}");
    // Unfolded and folded again, the hole stays.
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want);
    assert_eq!(flat_circles(&mut s).len(), 1);
}

/// A stud's or standoff's length is saved with it and does not change the hole; a nut has none.
#[test]
fn a_stud_takes_its_length_and_a_nut_takes_none() {
    let mut s = plate();
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [30, 30, T]}));
    assert_eq!(reply["hardware"]["length"].as_f64(), Some(10.0));
    assert_eq!(reply["hardware"]["part"], "stud.m4");
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 2.0).abs() < 1e-9, "{circles:?}");
    let at = json!({"position": [70, 30, T]});
    let mut p = |extra: Value| {
        let mut q = at.clone();
        q.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        hardware_refused(&mut s, q)
    };
    assert!(p(json!({"kind": "stud", "thread": "M4"})).contains("needs its `length`"));
    assert!(p(json!({"kind": "nut", "thread": "M4", "length": "5 mm"})).contains("has no `length`"));
    assert!(p(json!({"kind": "stud", "thread": "M4", "length": "0 mm"})).contains("`length` must be more than 0"));
    assert!(p(json!({"kind": "stud", "thread": "M4", "length": "1e9 mm"})).contains("`length` must be more than 0"));
}

/// A size the table lacks, a hole outside the makers' tolerance, a point off the sheet's face and
/// a part that is no sheet are refused, and a refusal leaves the design as it was.
#[test]
fn press_in_hardware_refuses_what_the_table_or_the_sheet_cannot_hold() {
    let mut s = plate();
    let on = json!({"position": [50, 30, T]});
    let mut p = |extra: Value| {
        let mut q = on.clone();
        q.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        hardware_refused(&mut s, q)
    };
    assert!(p(json!({"kind": "nut", "thread": "M7"})).contains("the table has no nut in `M7`"));
    assert!(p(json!({"kind": "standoff", "thread": "M6", "length": "8 mm"})).contains("its sizes are M3, M4, M5"));
    assert!(p(json!({"kind": "nut", "thread": "1/4-20 UNC"})).contains("the table has no nut"));
    assert!(p(json!({"kind": "nut", "thread": "M3", "diameter": "4.5 mm"})).contains("an M3 nut takes a hole of 4.25 to 4.33 mm"));
    assert!(
        p(json!({"kind": "stud", "thread": "M8", "length": "10 mm"}))
            .contains("Plate is 2 mm thick: an M8 stud is made for a sheet of at least 2.4 mm"),
        "a 2 mm sheet is thinner than an M8 stud's 2.4, said without markdown marks and with the article an M8 takes"
    );
    // Off the face of every body.
    assert!(p(json!({"kind": "nut", "thread": "M3", "position": [50, 30, 50]})).contains("not on a face"));
    // Not a sheet.
    let mut plain = session();
    run(&mut plain, "solid.box", json!({"length": 100, "width": 60, "height": T, "body_name": "Block"}));
    let e = hardware_refused(&mut plain, json!({"kind": "nut", "thread": "M3", "position": [50, 30, T]}));
    assert!(e.contains("not in a sheet metal part"), "{e}");
}

/// #17752: in an inch design a bare `length` or `diameter` means inches, as it does for every other
/// command: the table's 4.25 to 4.33 mm check and the length in the reply read it so. A bare
/// `diameter: 4.3` is 109 mm, refused, not 4.3 mm; a bare `length: 10` is 254 mm.
#[test]
fn press_in_hardware_in_an_inch_design_reads_bare_numbers_as_inches() {
    let mut s = plate();
    run(&mut s, "document.units", json!({"units": "in"}));
    let on = |extra: Value| {
        let mut q = json!({"position": [50, 30, T]});
        q.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        q
    };
    let e = hardware_refused(&mut s, on(json!({"kind": "nut", "thread": "M3", "diameter": "4.3"})));
    assert!(e.contains("takes a hole of 4.25 to 4.33 mm") && e.contains("109"), "{e}");
    let reply = run(&mut s, "sheet.hardware", on(json!({"kind": "stud", "thread": "M4", "length": "10"})));
    assert_eq!(reply["hardware"]["length"].as_f64(), Some(254.0), "{reply}");
    let id = reply["feature"].as_u64().unwrap();
    let Some(solidcraft_doc::FeatureKind::Hole { hardware: Some(h), .. }) = s.doc.feature(id).map(|f| f.kind.clone()) else {
        panic!("not a hardware hole");
    };
    assert_eq!(h.length.map(|e| e.to_string()), Some("10 in".to_string()), "stored in the design's unit, as the check read it");
    // A length too long to be real is refused in millimetres as the design's unit converts it.
    let longest = hardware_refused(&mut s, on(json!({"kind": "stud", "thread": "M4", "length": "100"})));
    assert!(longest.contains("`length` must be more than 0 and at most 1000 mm, not 2540"), "{longest}");
}

/// Press-in hardware is a plain through hole: the keys that shape any other hole (a depth, a
/// counterbore, a thread, a clearance fit, ...) are refused, not passed on to a hole that then
/// records hardware it is not the mounting hole of.
#[test]
fn press_in_hardware_takes_no_key_that_shapes_the_hole() {
    let mut s = plate();
    for (key, value) in [("depth", json!("1 mm")), ("type", json!("counterbore")), ("tip_angle", json!("118 deg")), ("to", json!([50, 30, 0]))] {
        let mut p = json!({"kind": "nut", "thread": "M3", "position": [50, 30, T]});
        p[key] = value;
        let e = hardware_refused(&mut s, p);
        assert!(e.contains("plain through hole") && e.contains(&format!("`{key}`")), "{key}: {e}");
    }
}

/// The hole must lie in sheet metal and nowhere else: a solid block the hole also passes through
/// (named in `targets`) is refused, as a call aimed at the block alone is.
#[test]
fn press_in_hardware_refuses_a_hole_that_also_cuts_a_solid_block() {
    let mut s = plate();
    run(&mut s, "solid.box", json!({"corner": [40, 20, -20], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    let e = hardware_refused(&mut s, json!({"kind": "nut", "thread": "M3", "position": [50, 30, T], "targets": ["Plate", "Block"]}));
    assert!(e.contains("cuts only sheet metal bodies"), "{e}");
}

/// Redefining a hardware hole goes through `sheet.hardware`, which keeps (or changes) the record;
/// `solid.hole` would drop it, so it is refused.
#[test]
fn a_hardware_hole_is_redefined_by_sheet_hardware() {
    let mut s = plate();
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M4", "position": [50, 30, T]}));
    let id = reply["feature"].as_u64().unwrap();
    let e = s
        .execute("timeline.redefine", &json!({"feature": id, "command": "solid.hole", "params": {"position": [50, 30, T], "diameter": 5}}))
        .expect_err("a plain redefine would drop the hardware")
        .to_string();
    assert!(e.contains("the mounting hole of an M4 flush nut: redefine it with `sheet.hardware`"), "{e}");
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "sheet.hardware", "params": {"kind": "flush_nut", "thread": "M5", "position": [40, 30, T]}}),
    );
    let Some(solidcraft_doc::FeatureKind::Hole { hardware: Some(h), .. }) = s.doc.feature(id).map(|f| f.kind.clone()) else {
        panic!("the hardware is gone");
    };
    assert_eq!((h.thread.as_str(), h.part.as_str()), ("M5", "flush-nut.m5"));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 3.96).abs() < 1e-9, "{circles:?}");
}

fn warning(reply: &Value) -> String {
    reply["warning"].as_str().unwrap_or("").to_string()
}

/// A hole centre nearer a free edge than the hardware's minimum (M3 nut: 4.8 mm) is a warning, the
/// hole is cut all the same; one far enough has none.
#[test]
fn a_hardware_hole_near_an_edge_warns() {
    let mut s = plate();
    let far = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 30, T]}));
    assert_eq!(warning(&far), "", "a centre 30 mm from every edge");
    let near = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [3, 30, T]}));
    let w = warning(&near);
    assert!(w.starts_with("The hole at (3, 30) is 3 mm from the nearest edge, cut-out or other hole") && w.contains("an M3 nut needs 4.8 mm"), "{w}");
    assert!(!w.contains("from a bend"), "{w}");
    assert_eq!(flat_circles(&mut s).len(), 2, "the hole is cut");
    // Another hole's rim counts as an edge: 4.8 mm minimum from a cut-out too. The two holes are 6 mm
    // apart centre to centre, 6 - 2.125 = 3.875 mm from the first's rim to this centre, and clear of each other.
    let beside = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 36, T]}));
    assert!(warning(&beside).contains("3.88 mm from the nearest edge, cut-out or other hole"), "{}", warning(&beside));
}

/// A centre too near a bend is a warning measured to where the bend starts, the boundary of the
/// bend's zone (read here from the flat pattern's `bend_zones`); the same hole far from the bend has
/// none. The hole is clear of the zone, so the sheet cuts it, but its centre is nearer than 4.8 mm.
#[test]
fn a_hardware_hole_near_a_bend_warns() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let near = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 8, T]}));
    let w = warning(&near);
    assert!(w.contains("mm from a bend (to where the bend starts)") && w.contains("an M3 nut needs 4.8 mm"), "{w}");
    assert!(!w.contains("nearest edge"), "{w}");
    // The distance is the centre's from the nearest side of the bend's zone in the flat.
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let at = flat["cutout_shapes"][0]["circle"]["center"][1].as_f64().unwrap_or(f64::NAN);
    let zone = &flat["bend_zones"][0];
    let side = |i: usize| (at - zone[i].as_f64().unwrap_or(f64::NAN)).abs();
    let shown: f64 = w.split(" mm from a bend").next().and_then(|t| t.rsplit(' ').next()).and_then(|n| n.parse().ok()).unwrap_or(f64::NAN);
    assert!((shown - side(2).min(side(3))).abs() < 0.006, "{shown} vs the zone {zone} and the centre at {at}: {w}");
    let far = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 30, T]}));
    assert_eq!(warning(&far), "");
}

/// A pattern or mirror records hardware only when every hole it copies is the mounting hole of the
/// same hardware. Copying a hardware hole together with a plain hole records none of the copies, and
/// says so: the plain hole's copy is no nut, and the nut's copy is not guessed at.
#[test]
fn a_pattern_of_hardware_and_plain_holes_records_no_copy_and_says_so() {
    let mut s = plate();
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 15, T], "name": "Nut"}));
    run(&mut s, "solid.hole", json!({"position": [30, 45, T], "diameter": 3, "name": "Plain"}));
    let listed = |s: &mut Session| run(s, "sheet.flat_pattern", json!({}))["hardware"].as_array().cloned().unwrap_or_default();
    assert_eq!(listed(&mut s).len(), 1, "the nut");
    let reply = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Nut", "Plain"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    assert_eq!(flat_circles(&mut s).len(), 4, "every copy is cut");
    let w = warning(&reply);
    assert!(w.contains("different press-in hardware") && w.contains("not recorded"), "{w}");
    let now = listed(&mut s);
    assert_eq!(now.len(), 1, "no copy is recorded, least of all the plain hole's: {now:?}");
    assert!((now[0]["position"][0].as_f64().unwrap_or(f64::NAN) - 30.0).abs() < 1e-6, "{now:?}");
    // A pattern of one kind of hardware alone still records every copy.
    let mut s = plate();
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 15, T], "name": "Nut"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Nut"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    assert_eq!(listed(&mut s).len(), 2);
}

/// A centre inside a bend's zone is in the bend, however wide the zone is: a wide bend's middle is
/// farther than the minimum from both sides of its zone, and must warn all the same. Cut while the
/// sheet is unfolded (folded, the sheet refuses a hole through a bend).
#[test]
fn a_hardware_hole_inside_a_wide_bend_zone_warns() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20, "radius": "10 mm"}));
    run(&mut s, "sheet.unfold", json!({}));
    let zone = run(&mut s, "sheet.flat_pattern", json!({}))["bend_zones"][0].clone();
    let (y0, y1) = (zone[2].as_f64().unwrap_or(f64::NAN), zone[3].as_f64().unwrap_or(f64::NAN));
    let middle = (y0 + y1) / 2.0;
    assert!((y1 - y0) / 2.0 > 4.8 + 1.0, "the zone's middle is farther than the minimum from both sides: {zone}");
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, middle, T]}));
    let w = warning(&reply);
    assert!(w.contains("is in a bend") && w.contains("an M3 nut needs its centre 4.8 mm from where a bend starts"), "{w}");
    assert!(!w.contains("mm from a bend"), "{w}");
    // Clear of the zone by more than the minimum: none.
    let far = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, y1 + 12.0, T]}));
    assert_eq!(warning(&far), "");
}

/// A sheet that is rebuilt thinner than the hardware (the gauge changed) only warns: the timeline
/// still evaluates. (`sheet.hardware` run on a sheet that thin refuses.)
#[test]
fn a_sheet_made_thinner_than_its_hardware_warns_and_still_builds() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "flush_nut", "thread": "M3", "position": [50, 30, T]}));
    let id = reply["feature"].as_u64().unwrap();
    assert_eq!(warning(&reply), "");
    rule(&mut s, "Test", 1.0, 0.44, 1.0, 0.5);
    let result = s.model.result(id).cloned().expect("the hardware feature was evaluated");
    assert!(result.error.is_none(), "a thinner gauge must not break the timeline: {:?}", result.error);
    let w = result.warning.unwrap_or_default();
    assert!(w.contains("is 1 mm thick") && w.contains("an M3 flush nut is made for a sheet of at least 1.5 mm"), "{w}");
    assert!(w.starts_with("Body1 is 1 mm thick: ") && !w.contains('`'), "a message starts with a capital and has no markdown marks: {w}");
}

/// A mounting hole made from a parameter that is later changed out of the makers' tolerance (an M3
/// nut: 4.25 to 4.33 mm) warns on the rebuild and still builds; back in tolerance it has none.
#[test]
fn a_hardware_hole_changed_out_of_tolerance_warns_and_still_builds() {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "drill", "expression": "4.25 mm"}));
    let reply = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [50, 30, T], "diameter": "drill"}));
    let id = reply["feature"].as_u64().unwrap();
    assert_eq!(warning(&reply), "");
    run(&mut s, "parameters.change", json!({"name": "drill", "expression": "6 mm"}));
    let result = s.model.result(id).cloned().expect("the hardware feature was evaluated");
    assert!(result.error.is_none(), "{:?}", result.error);
    let w = result.warning.unwrap_or_default();
    assert!(w.starts_with("The hole at (50, 30) is 6 mm across") && w.contains("an M3 nut takes a hole of 4.25 to 4.33 mm"), "{w}");
    run(&mut s, "parameters.change", json!({"name": "drill", "expression": "4.3 mm"}));
    let result = s.model.result(id).cloned().expect("the hardware feature was evaluated");
    assert_eq!(result.warning.unwrap_or_default(), "");
}

/// A mirrored copy of a sheet is sheet metal with its flat pattern (`SurfaceSheet::copied`): the
/// hardware holes of the source are the copy's, at the mirror image of their centres, with the DXF
/// notes beside them.
#[test]
fn a_mirrored_sheet_copy_keeps_its_hardware() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [20, 30, T]}));
    run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [70, 40, T]}));
    let source = run(&mut s, "sheet.flat_pattern", json!({"body": "Plate"}));
    let listed = |f: &Value| f["hardware"].as_array().cloned().unwrap_or_default();
    assert_eq!(listed(&source).len(), 2, "{source}");
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ"}));
    let copy = s.model.state().bodies[1].name.clone();
    let mirrored = run(&mut s, "sheet.flat_pattern", json!({"body": copy}));
    let (was, now) = (listed(&source), listed(&mirrored));
    assert_eq!(now.len(), 2, "the copy keeps its hardware: {mirrored}");
    for (a, b) in was.iter().zip(&now) {
        assert_eq!((&a["part"], &a["thread"], &a["length"]), (&b["part"], &b["thread"], &b["length"]));
        let at = |v: &Value, i: usize| v["position"][i].as_f64().unwrap_or(f64::NAN);
        // The flat is turned over about its y axis: x becomes -x, y stays.
        assert!((at(a, 0) + at(b, 0)).abs() < 1e-9 && (at(a, 1) - at(b, 1)).abs() < 1e-9, "{a} against {b}");
    }
    let dxf = run(&mut s, "sheet.export_dxf", json!({"body": copy, "hardware_notes": true}))["dxf"].as_str().unwrap_or("").to_string();
    assert!(dxf.contains("M3 nut") && dxf.contains("M4 stud 10 mm"), "the copy's DXF names its hardware");
}

/// A sheet drawn at an angle has holes whose arcs went through float work (the sketch's rotation, the
/// panels' placement, an unfold and a fold, a mirror): they are still found, as the hardware they
/// are, with its DXF note and its edge warning, at every step. The whole-circle recognition the flat
/// is read by is exact, so this is where a rounding in a hole's arcs would drop it.
#[test]
fn hardware_in_a_sheet_drawn_at_an_angle_is_found_through_every_rebuild() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    let (sin, cos) = 33f64.to_radians().sin_cos();
    let turned = |x: f64, y: f64| json!([x * cos - y * sin, x * sin + y * cos]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Skew"}));
    run(&mut s, "sketch.line", json!({"points": [turned(0.0, 0.0), turned(100.0, 0.0), turned(100.0, 60.0), turned(0.0, 60.0)], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Skew"}));
    let place = |x: f64, y: f64| json!([x * cos - y * sin, x * sin + y * cos, T]);
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": place(50.0, 30.0)}));
    run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": place(75.0, 40.0)}));
    let near = run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": place(3.0, 30.0)}));
    assert!(warning(&near).starts_with("The hole at"), "the edge warning in a turned frame: {}", warning(&near));
    let found = |s: &mut Session, body: &str| run(s, "sheet.flat_pattern", json!({"body": body}))["hardware"].as_array().map_or(0, Vec::len);
    let noted = |s: &mut Session, body: &str| {
        let dxf = run(s, "sheet.export_dxf", json!({"body": body, "hardware_notes": true}))["dxf"].as_str().unwrap_or("").to_string();
        ["M3 nut", "M4 stud 10 mm"].iter().all(|note| dxf.contains(note))
    };
    let body = s.model.state().surface_sheets[0].body.clone();
    assert_eq!(found(&mut s, &body), 3);
    assert!(noted(&mut s, &body));
    run(&mut s, "sheet.unfold", json!({}));
    assert_eq!(found(&mut s, &body), 3, "unfolded");
    run(&mut s, "sheet.refold", json!({}));
    assert_eq!(found(&mut s, &body), 3, "folded again");
    run(&mut s, "sheet.flange", json!({"edges": [place(50.0, 0.0)], "height": 15}));
    assert_eq!(found(&mut s, &body), 3, "after a flange on the edge");
    assert!(noted(&mut s, &body));
    run(&mut s, "solid.mirror", json!({"bodies": [body], "plane": "YZ"}));
    let copy = s.model.state().bodies[1].name.clone();
    assert_eq!(found(&mut s, &copy), 3, "the mirrored copy");
    assert!(noted(&mut s, &copy));
}

/// Hardware is kept by the sheet through what is done to it later: a flange on another edge, an
/// unfold and a refold, and a rule's gauge change. The list and the DXF notes are still there, the
/// holes where they were.
#[test]
fn hardware_survives_later_sheet_features_and_unfolding() {
    let mut s = plate();
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 30, T]}));
    let list = |s: &mut Session| run(s, "sheet.flat_pattern", json!({"body": "Plate"}))["hardware"].as_array().cloned().unwrap_or_default();
    let noted = |s: &mut Session| {
        run(s, "sheet.export_dxf", json!({"body": "Plate", "hardware_notes": true}))["dxf"].as_str().unwrap_or("").contains("M3 nut")
    };
    let first = list(&mut s);
    assert_eq!(first.len(), 1);
    assert!(noted(&mut s));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    assert_eq!(list(&mut s), first, "after a flange on another edge");
    assert!(noted(&mut s));
    run(&mut s, "sheet.unfold", json!({}));
    assert_eq!(list(&mut s), first, "unfolded");
    assert!(noted(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert_eq!(list(&mut s), first, "folded again");
    assert!(noted(&mut s));
    run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "8 mm", "position": [70, 30, T]}));
    assert_eq!(list(&mut s).len(), 2, "a second piece of hardware after the flange and the fold");
}

/// #17752: the flat pattern lists each press-in hardware hole (kind, thread, a stud's length, the
/// part id, the hole's centre and diameter) at the place of its cut-out, and no plain hole; a
/// design with no hardware has no `hardware` key; a pattern of a hardware hole lists every copy;
/// a hole a later cut takes away is not listed.
#[test]
fn the_flat_pattern_lists_each_hardware_hole() {
    let mut s = plate();
    assert!(flat(&mut s).get("hardware").is_none(), "no hardware, no key");
    run(&mut s, "sheet.hardware", json!({"kind": "nut", "thread": "M3", "position": [30, 30, T], "name": "Nut"}));
    run(&mut s, "sheet.hardware", json!({"kind": "stud", "thread": "M4", "length": "10 mm", "position": [70, 30, T]}));
    run(&mut s, "solid.hole", json!({"position": [50, 10, T], "diameter": 3}));
    let f = flat(&mut s);
    let listed = f["hardware"].as_array().cloned().unwrap_or_default();
    assert_eq!(listed.len(), 2, "{f}");
    let circles = flat_circles(&mut s);
    assert_eq!(circles.len(), 3, "the plain hole is a cut-out too");
    let at = |h: &Value| [h["position"][0].as_f64().unwrap_or(f64::NAN), h["position"][1].as_f64().unwrap_or(f64::NAN)];
    for h in &listed {
        let d = h["hole_diameter"].as_f64().unwrap_or(f64::NAN);
        assert!(
            circles.iter().any(|(r, c)| (r * 2.0 - d).abs() < 1e-9 && (c[0] - at(h)[0]).abs() < 1e-9 && (c[1] - at(h)[1]).abs() < 1e-9),
            "{h} is no cut-out of the flat"
        );
    }
    let (nut, stud) = (&listed[0], &listed[1]);
    assert_eq!((nut["kind"].as_str(), nut["thread"].as_str(), nut["part"].as_str()), (Some("nut"), Some("M3"), Some("nut.m3")));
    assert_eq!((nut["length"].is_null(), nut["hole_diameter"].as_f64()), (true, Some(4.25)));
    assert_eq!((stud["kind"].as_str(), stud["part"].as_str(), stud["length"].as_f64()), (Some("stud"), Some("stud.m4"), Some(10.0)));
    // The nut and the stud are 40 mm apart along x, as placed.
    assert!(((at(stud)[0] - at(nut)[0]).abs() - 40.0).abs() < 1e-9 && (at(stud)[1] - at(nut)[1]).abs() < 1e-9, "{listed:?}");
    // A pattern copies the hardware with the hole.
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Nut"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 12}));
    assert_eq!(flat(&mut s)["hardware"].as_array().map(Vec::len), Some(3), "the copy is listed too");
    // A cut that takes a hardware hole away takes it off the list.
    run(&mut s, "solid.box", json!({"corner": [60, 20, -5], "length": 20, "width": 20, "height": 20, "operation": "cut"}));
    assert_eq!(flat(&mut s)["hardware"].as_array().map(Vec::len), Some(2), "the stud's hole is gone");
}

fn page(says: &str) -> Value {
    json!({"url": "https://example.com/rules", "read": "2026-11-25", "says": says})
}

fn multiple(times: f64) -> Value {
    json!({"value": times, "relative_to": "thickness", "sources": [page("a multiple of the thickness")]})
}

fn file_rule(id: &str) -> Value {
    json!({"id": id, "sources": [page("the file rule")]})
}

fn export(layers: &str, bend_lines: bool) -> Value {
    json!({"layers": layers, "bend_lines": bend_lines, "sources": [page("the export it asks for")]})
}

/// The synthetic shops `sheet.check_shop` is held to below; none is a real shop, and they are
/// saved as presets (`shops`) to check by id. `shop_a`: stock 0.5 to 6 mm, flange 4 T and 2.5 T
/// (pages that disagree), one cut layer and no bend lines asked for. `shop_b`: no file rules, a
/// layer per role with the bend lines asked for. `shop_c`: listed stock, one thickness all
/// over, one cut layer with the bend lines apart asked for, closed contours, a line at each bend.
fn shop_profile(id: &str) -> Value {
    let (name, export, rules) = match id {
        "shop_a" => (
            "Shop A",
            export("single", false),
            vec![
                json!({"id": "stock.thickness", "disagreement": true, "stock": [{"min_mm": 0.5, "max_mm": 6.0, "sources": [page("the sheets it cuts")]}]}),
                json!({"id": "flange.min", "disagreement": true, "limits": [multiple(4.0), multiple(2.5)]}),
                file_rule("file.dxf_single_layer"),
                file_rule("file.dxf_closed_contours"),
                file_rule("file.text_outlined"),
            ],
        ),
        "shop_b" => (
            "Shop B",
            export("roles", true),
            vec![json!({"id": "stock.thickness", "stock": [{"min_mm": 0.5, "max_mm": 6.0, "sources": [page("the sheets it cuts")]}]})],
        ),
        _ => (
            "Shop C",
            export("cut", true),
            vec![
                json!({"id": "stock.thickness", "stock": [{"thicknesses_mm": [1.5, 2.0, 3.0, 4.0, 6.0], "sources": [page("the sizes it stocks")]}]}),
                file_rule("file.uniform_thickness"),
                file_rule("file.dxf_single_layer"),
                file_rule("file.dxf_closed_contours"),
                json!({"id": "file.dxf_bend_lines", "bend_lines": "present", "sources": [page("a line at each bend")]}),
            ],
        ),
    };
    json!({"id": id, "name": name, "dxf_export": export, "rules": rules})
}

/// Save the three synthetic shops as presets, in this order: `shop_a`, `shop_b`, `shop_c`.
fn shops(s: &mut Session) {
    for id in ["shop_a", "shop_b", "shop_c"] {
        run(s, "sheet.save_shop_preset", json!({"profile": shop_profile(id)}));
    }
}

/// `sheet.check_shop` (#20113): the reply's findings of rule `id`.
fn shop_findings(reply: &Value, id: &str) -> Vec<Value> {
    reply["findings"].as_array().cloned().unwrap_or_default().into_iter().filter(|f| f["rule"] == id).collect()
}

/// A clean 2 mm plate with a 6 mm hole passes the generic profile: needs of T = 2 mm
/// for the hole and 2 T = 4 mm to an edge are met (the hole is 30 mm from the nearest edge); the
/// reply names the shop and the sheet, lists what was and was not looked at, and changes nothing.
#[test]
fn a_clean_plate_passes_the_generic_shop_check() {
    let mut s = plate();
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "diameter": 6}));
    let before = s.doc.to_json();
    // The flat DXF is checked as the generic profile recommends it be exported (on one layer):
    // with the export's own layers by role, its outline and the hole would be on two.
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "generic"}));
    assert_eq!(reply["dxf"], json!({"layers": "single", "bend_lines": false, "bend_notes": false, "hardware_notes": false, "from": "recommended"}));
    assert_eq!(s.doc.to_json(), before, "read-only");
    assert_eq!((reply["shop"]["id"].as_str(), reply["shop"]["name"].as_str()), (Some("generic"), Some("Generic")));
    assert_eq!(reply["thickness"].as_f64(), Some(T));
    assert_eq!(reply["findings"].as_array().map(Vec::len), Some(0), "{reply}");
    let checked: Vec<&str> = reply["checked"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(checked.contains(&"hole.min_diameter") && checked.contains(&"hole.to_edge") && checked.contains(&"file.one_body"), "{checked:?}");
    let not_checked: Vec<&str> = reply["not_checked"].as_array().unwrap().iter().filter_map(|n| n["rule"].as_str()).collect();
    // A plate with no bend has no flange: the rule is looked at, with nothing to find.
    assert!(checked.contains(&"flange.min") && !not_checked.contains(&"flange.min"), "{checked:?} {not_checked:?}");
    assert!(not_checked.contains(&"stock.thickness"), "{not_checked:?}");
}

/// A 0.6 mm hole in 2 mm sheet is under Generic's minimum of one thickness, T = 2 mm (it was
/// max(0.5 T, 1) = 1 mm).

#[test]
fn a_hole_under_the_shops_minimum_is_a_finding_with_the_limit() {
    let mut s = plate();
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "diameter": 0.6}));
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "generic"}));
    let f = shop_findings(&reply, "hole.min_diameter");
    assert_eq!(f.len(), 1, "{reply}");
    assert!((f[0]["value"].as_f64().unwrap_or(f64::NAN) - 0.6).abs() < 1e-6 && f[0]["limit"].as_f64() == Some(2.0), "{}", f[0]);
    assert_eq!(f[0]["severity"], "error");
    assert!(f[0]["message"].as_str().unwrap_or("").contains("\u{d8}0.6 mm") && f[0]["at"].is_array(), "{}", f[0]);
    // Generic's basis is general practice, not a page: no address is given.
    assert!(f[0]["sources"].as_array().is_some_and(Vec::is_empty));
}

/// A shop that stocks 0.5 to 6 mm (`shop_b`): a 7 mm sheet is not stock.
#[test]
fn a_sheet_outside_the_shops_stock_is_a_finding() {
    let mut s = session();
    shops(&mut s);
    rule(&mut s, "Thick", 7.0, 0.44, 7.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 7, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, 7]}));
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "shop_b"}));
    let f = shop_findings(&reply, "stock.thickness");
    assert_eq!(f.len(), 1, "{reply}");
    assert_eq!((f[0]["value"].as_f64(), f[0]["severity"].as_str()), (Some(7.0), Some("error")));
    assert!(f[0]["message"].as_str().unwrap_or("").contains("7 mm thick"));
    // A shop with listed sizes has none of 7 mm either.
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "shop_c"}));
    assert_eq!(shop_findings(&reply, "stock.thickness").len(), 1, "shop_c: 7 mm is no listed size either");
}

/// A hole near a bend, measured as the flat has it: the generic limit is 2.5 T + R = 2.5 * 2 + 2 =
/// 7 mm (R = 2; it was the strictest of 2 T and 2 T + R = 6 mm, a warning); the hole is in the
/// bend's zone or the distance from its rim to the zone's edge is what the finding says (the
/// shops measure from the hole's edge: the centre's distance less the 3 mm radius).
#[test]
fn a_hole_near_a_bend_is_a_shop_finding_with_the_zone_distance() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    // Off the bend (a hole crossing it is refused), its centre within the 7 mm limit of the zone.
    run(&mut s, "solid.hole", json!({"position": [50, 9, T], "diameter": 6}));
    run(&mut s, "solid.hole", json!({"position": [50, 40, T], "diameter": 6}));
    let zone = flat(&mut s)["bend_zones"][0].clone();
    let [y0, y1] = [zone[2].as_f64().unwrap_or(f64::NAN), zone[3].as_f64().unwrap_or(f64::NAN)];
    let circles = flat_circles(&mut s);
    assert_eq!(circles.len(), 2, "{circles:?}");
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "generic"}));
    let f = shop_findings(&reply, "hole.to_bend");
    for (_, c) in &circles {
        // The distance to a zone spanning the plate's width, by hand.
        let centre = if (y0..=y1).contains(&c[1]) { 0.0 } else { (c[1] - y0).abs().min((c[1] - y1).abs()) };
        let d = (centre - 3.0).max(0.0);
        let found = f
            .iter()
            .find(|x| x["at"][0].as_f64().is_some_and(|x| (x - c[0]).abs() < 1e-6) && x["at"][1].as_f64().is_some_and(|y| (y - c[1]).abs() < 1e-6));
        assert_eq!(found.is_some(), d + 1e-9 < 7.0, "hole at {c:?}, zone y {y0}..{y1}: {f:?}");
        if let Some(found) = found {
            assert_eq!((found["limit"].as_f64(), found["severity"].as_str()), (Some(7.0), Some("error")));
            assert!((found["value"].as_f64().unwrap_or(f64::NAN) - d).abs() < 1e-6, "{found}");
        }
    }
}

/// The shops measure from the hole's rim: a 4 mm hole 5 mm (centre) from the plate's edge is 3 mm
/// from it, under the generic 4 mm, though its centre is past 4 mm; a hole 30 mm in is fine.
#[test]
fn a_hole_is_measured_from_its_rim_to_the_edge() {
    let mut s = plate();
    run(&mut s, "solid.hole", json!({"position": [5, 30, T], "diameter": 4}));
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "diameter": 4}));
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "generic"}));
    let f = shop_findings(&reply, "hole.to_edge");
    assert_eq!(f.len(), 1, "{reply}");
    assert!((f[0]["value"].as_f64().unwrap_or(f64::NAN) - 3.0).abs() < 1e-6, "{}", f[0]);
    assert_eq!(f[0]["limit"].as_f64(), Some(4.0));
    assert!(f[0]["message"].as_str().unwrap_or("").contains("has its rim 3 mm from the nearest edge"), "{}", f[0]);
}

/// A countersink thins the sheet round its hole: the one-thickness rule does not measure it, so it
/// is listed as not checked rather than passed.
#[test]
fn a_countersink_is_said_not_to_be_checked_for_one_thickness() {
    let mut s = plate();
    shops(&mut s);
    let said = |s: &mut Session| {
        let reply = run(s, "sheet.check_shop", json!({"shop": "shop_c"}));
        reply["not_checked"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .any(|n| n["rule"] == "file.uniform_thickness" && n["why"].as_str().unwrap_or("").contains("countersink"))
    };
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "diameter": 6}));
    assert!(!said(&mut s), "a plain hole thins nothing");
    run(&mut s, "solid.hole", json!({"position": [20, 30, T], "type": "countersink", "diameter": 3.35, "cs_diameter": 7.85, "cs_angle": "90 deg"}));
    assert!(said(&mut s), "{}", run(&mut s, "sheet.check_shop", json!({"shop": "shop_c"})));
}

/// A perforation field's holes are not measured for spacing: the two spacing rules say so, and the
/// diameter rule is still looked at.
#[test]
fn a_perforation_is_said_not_to_be_measured_for_spacing() {
    let mut s = plate();
    run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "10", "margin": "5", "pattern": "square"}));
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "generic"}));
    let why = |rule: &str| {
        reply["not_checked"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|n| n["rule"] == rule)
            .map(|n| n["why"].as_str().unwrap_or("").to_string())
            .collect::<Vec<_>>()
    };
    for rule in ["hole.to_edge", "hole.to_bend"] {
        assert!(why(rule).iter().any(|w| w.contains("perforation") && w.contains("spacing")), "{rule}: {reply}");
    }
    assert!(why("hole.min_diameter").iter().all(|w| !w.contains("perforation")), "{reply}");
}

/// A thread of another body is not the sheet's: with a profile that wants threads modelled, a
/// listed (cosmetic) thread in a solid block beside the sheet is no finding of the sheet's check,
/// and one in the sheet is.
#[test]
fn a_thread_of_another_body_is_not_the_sheets() {
    let mut s = plate();
    run(&mut s, "solid.box", json!({"corner": [200, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [210, 10, 20], "thread": "M4", "depth": 8, "name": "Tapped"}));
    let profile = json!({"name": "Mine", "rules": [{"id": "thread.modelling", "wanted": "modelled",
        "sources": [{"url": "https://example.com/rules", "read": "2026-11-25", "says": "threads are modelled"}]}]});
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": profile.clone()}));
    assert!(shop_findings(&reply, "thread.modelling").is_empty(), "the block's thread: {reply}");
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "thread": "M4", "name": "InSheet"}));
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": profile}));
    let f = shop_findings(&reply, "thread.modelling");
    assert_eq!(f.len(), 1, "{reply}");
    assert!(f[0]["message"].as_str().unwrap_or("").contains("InSheet"), "{}", f[0]);
}

/// A flange's reach is measured in the flat, square to the bend, from where the bend starts: the
/// plate's two sides of the bend reach as far as the flat's outline goes either side of the bend's
/// zone (by hand, from the outline's extent and the zone's edges). A rule with a minimum between the
/// two is broken by the shorter side alone, at the bend's middle; a preset's 4 T (8 mm) is held to.
#[test]
fn a_short_flange_is_a_shop_finding_with_the_reach_from_the_bend() {
    let mut s = plate();
    shops(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let ys: Vec<f64> = flat["outline"].as_array().unwrap().iter().flat_map(|l| l.as_array().unwrap().iter().filter_map(|p| p[1].as_f64())).collect();
    let (lo, hi) = (ys.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let zone = &flat["bend_zones"][0];
    let [y0, y1] = [zone[2].as_f64().unwrap_or(f64::NAN), zone[3].as_f64().unwrap_or(f64::NAN)];
    let (below, above) = (y0 - lo, hi - y1);
    assert!((below - above).abs() > 1.0, "the two sides differ: {below} and {above}");
    let limit = (below + above) / 2.0;
    let rule = json!({"id": "flange.min", "limits": [{"value": limit, "sources": [{"url": "https://example.com/acme", "read": "2026-11-25", "says": "a made-up minimum"}]}]});
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": {"name": "Acme", "rules": [rule]}}));
    let f = shop_findings(&reply, "flange.min");
    assert_eq!(f.len(), 1, "{reply}");
    assert!((f[0]["value"].as_f64().unwrap_or(f64::NAN) - below.min(above)).abs() < 1e-6, "{} against {below} and {above}", f[0]);
    assert!((f[0]["limit"].as_f64().unwrap_or(f64::NAN) - limit).abs() < 1e-9, "{}", f[0]);
    let bend = &flat["bends"][0];
    for axis in 0..2 {
        let mid = (bend["start"][axis].as_f64().unwrap_or(f64::NAN) + bend["end"][axis].as_f64().unwrap_or(f64::NAN)) / 2.0;
        assert!((f[0]["at"][axis].as_f64().unwrap_or(f64::NAN) - mid).abs() < 1e-6, "{}", f[0]);
    }
    // shop_a's strictest, 4 T = 8 mm: a finding only for a side under 8 mm.
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "shop_a"}));
    assert_eq!(shop_findings(&reply, "flange.min").len(), [below, above].iter().filter(|r| **r + 1e-9 < 8.0).count(), "{reply}");
}

/// The flat DXF's file rules are read from what the export would write: a plate with a bend and a
/// cut-out puts its outline and the hole on two layers (CUT, OUTLINE) with the bend line on its
/// own; shop_c wants one cut layer and a line at each bend. The options the call names move
/// the findings the way the export's would, and each finding names the option that fixes it.
#[test]
fn the_flat_dxf_is_checked_for_the_options_it_would_be_exported_with() {
    let mut s = plate();
    shops(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [50, 40, T], "diameter": 6}));
    let check = |s: &mut Session, shop: &str, dxf: Value, id: &str| {
        let reply = run(s, "sheet.check_shop", json!({"shop": shop, "dxf": dxf}));
        shop_findings(&reply, id).into_iter().map(|f| f["message"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()
    };
    // By default: two cut layers, the bend line apart from them.
    let single = check(&mut s, "shop_c", json!({}), "file.dxf_single_layer");
    assert_eq!(single.len(), 1, "{single:?}");
    assert!(single[0].contains("on 2 layers (CUT and OUTLINE)") && single[0].contains("export with layers: cut"), "{}", single[0]);
    assert!(check(&mut s, "shop_c", json!({}), "file.dxf_bend_lines").is_empty());
    // With layers: single, the cut layer is one, and the bend line is on it too.
    let one = check(&mut s, "shop_c", json!({"layers": "single"}), "file.dxf_single_layer");
    assert_eq!(one.len(), 1, "{one:?}");
    assert!(one[0].contains("the 1 bend line(s) are on the cut layer too"), "{}", one[0]);
    let lines = check(&mut s, "shop_c", json!({"layers": "single"}), "file.dxf_bend_lines");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("export with layers: cut") && !lines[0].contains("layers: roles"), "{}", lines[0]);
    // Without the bend lines: one layer is met, and the bend line is missing.
    let off = json!({"layers": "single", "bend_lines": false});
    assert!(check(&mut s, "shop_c", off.clone(), "file.dxf_single_layer").is_empty());
    let missing = check(&mut s, "shop_c", off, "file.dxf_bend_lines");
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].contains("leaves out the 1 bend line(s)") && missing[0].contains("export with bend_lines: true"), "{}", missing[0]);
    // The sheet has no junction cut and every contour closes; text is outlines until notes are asked.
    assert!(check(&mut s, "shop_c", json!({}), "file.dxf_closed_contours").is_empty());
    assert!(check(&mut s, "shop_a", json!({}), "file.text_outlined").is_empty());
    let notes = check(&mut s, "shop_a", json!({"bend_notes": true}), "file.text_outlined");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("1 note(s) as text entities") && notes[0].contains("export without bend_notes"), "{}", notes[0]);
    // shop_b states no flat file rule: said, not passed.
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "shop_b"}));
    assert!(reply["not_checked"].as_array().unwrap().iter().any(|n| n["rule"] == "file.dxf_single_layer"), "{reply}");
    // A bad option is refused with its name.
    let bad = s.execute("sheet.check_shop", &json!({"shop": "generic", "dxf": {"layers": "many"}})).expect_err("accepted").to_string();
    assert!(bad.contains("layers") || bad.contains("roles"), "{bad}");
}

/// With no `dxf`, the check starts from the export the shop recommends, and says which: a bent
/// part with a cut-out has no file finding under the shops (the bug: it was checked for
/// one layer with the bend lines on it, an error about the export's settings and not the part).
/// A `dxf` still overrides, and one layer with the bend lines on it is still an error.
#[test]
fn the_dxf_is_checked_as_the_shop_recommends_unless_the_call_says_otherwise() {
    let mut s = plate();
    shops(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [50, 40, T], "diameter": 6}));
    let file_findings = |reply: &Value| -> Vec<String> {
        reply["findings"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f["rule"].as_str().is_some_and(|r| r.starts_with("file.dxf") || r == "file.text_outlined"))
            .map(|f| f["message"].as_str().unwrap_or("").to_string())
            .collect()
    };
    let echo = |layers: &str, bend_lines: bool, from: &str| json!({"layers": layers, "bend_lines": bend_lines, "bend_notes": false, "hardware_notes": false, "from": from});
    for (shop, layers, bend_lines) in [("generic", "single", false), ("shop_a", "single", false), ("shop_b", "roles", true), ("shop_c", "cut", true)]
    {
        let reply = run(&mut s, "sheet.check_shop", json!({"shop": shop}));
        assert_eq!(file_findings(&reply), Vec::<String>::new(), "{shop}: {reply}");
        assert_eq!(reply["dxf"], echo(layers, bend_lines, "recommended"), "{shop}");
    }
    // The recommendation is what the export writes: shop_c's one cut layer has the bend line
    // on a layer of its own, and the cutter's file has no bend line at all.
    let cut = run(&mut s, "sheet.export_dxf", json!({"layers": "cut"}))["dxf"].as_str().unwrap_or_default().to_string();
    assert!(cut.contains("BEND_UP") || cut.contains("BEND_DOWN"), "bend lines keep their layer");
    let cutter = run(&mut s, "sheet.export_dxf", json!({"layers": "single", "bend_lines": false}))["dxf"].as_str().unwrap_or_default().to_string();
    assert!(!cutter.contains("BEND_UP") && !cutter.contains("BEND_DOWN"), "no bend line in the cutter's file");
    // The call's own options override: one layer with the bend line on it is an error for the
    // shop that would cut it and the shop that wants it marked apart, and the reply says so.
    for shop in ["generic", "shop_a", "shop_c"] {
        let reply = run(&mut s, "sheet.check_shop", json!({"shop": shop, "dxf": {"layers": "single"}}));
        assert_eq!(reply["dxf"], echo("single", true, "asked"), "{shop}");
        let found = file_findings(&reply);
        assert!(found.iter().any(|m| m.contains("the 1 bend line(s) are on the cut layer")), "{shop}: {found:?}");
    }
    // The export's defaults, asked for: two cut layers for the shops that want one.
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": "generic", "dxf": {}}));
    assert_eq!(reply["dxf"], echo("roles", true, "asked"));
    assert_eq!(shop_findings(&reply, "file.dxf_single_layer").len(), 1, "{reply}");
    // A profile without a recommendation is checked for the export's defaults, and says so.
    let profile = json!({"name": "Mine", "rules": [{"id": "file.dxf_single_layer", "sources": [{"url": "https://example.com/rules", "read": "2026-11-25", "says": "one cut layer"}]}]});
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": profile}));
    assert_eq!(reply["dxf"], echo("roles", true, "default"));
    assert_eq!(shop_findings(&reply, "file.dxf_single_layer").len(), 1, "{reply}");
    // The same profile with a recommendation starts from it.
    let mut with_rec = profile;
    with_rec["dxf_export"] = json!({"layers": "single", "bend_lines": false, "sources": [{"url": "https://example.com/rules", "read": "2026-11-25", "says": "one layer"}]});
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": with_rec}));
    assert_eq!(reply["dxf"], echo("single", false, "recommended"));
    assert!(shop_findings(&reply, "file.dxf_single_layer").is_empty(), "{reply}");
}

/// A profile as an object, a built-in id in any case, and what is refused.
#[test]
fn the_shop_is_a_built_in_id_or_a_profile_object_and_a_bad_one_is_refused() {
    let mut s = plate();
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "diameter": 6}));
    let profile = json!({"name": "Mine", "rules": [{"id": "hole.min_diameter", "limits": [{"value": 10.0,
        "sources": [{"url": "https://example.com/rules", "read": "2026-11-25", "says": "ten millimetres"}]}]}]});
    let reply = run(&mut s, "sheet.check_shop", json!({"shop": profile}));
    assert_eq!(reply["shop"]["id"], "custom");
    let f = shop_findings(&reply, "hole.min_diameter");
    assert_eq!((f.len(), f[0]["limit"].as_f64()), (1, Some(10.0)), "{reply}");
    assert_eq!(run(&mut s, "sheet.check_shop", json!({"shop": "GENERIC"}))["shop"]["name"], "Generic", "ids ignore case");
    let before = s.doc.to_json();
    let refused = |s: &mut Session, p: Value| s.execute("sheet.check_shop", &p).expect_err(&format!("{p} was accepted")).to_string();
    let unknown = refused(&mut s, json!({"shop": "acme"}));
    assert!(unknown.contains("is not a shop profile") && unknown.contains("there are no presets saved"), "{unknown}");
    assert!(refused(&mut s, json!({"shop": {"name": "Bad", "rules": []}})).contains("`shop`"));
    assert!(
        refused(&mut s, json!({"shop": {"name": "Bad", "rules": [{"id": "hole.min_diameter", "limits": [{"value": 0, "sources": []}]}]}}))
            .contains("`shop`")
    );
    assert!(refused(&mut s, json!({"shop": "/nonexistent/shop.json"})).contains("/nonexistent/shop.json"));
    assert!(refused(&mut s, json!({})).contains("shop"));
    assert!(refused(&mut s, json!({"shop": "generic", "body": "Nothing"})).contains("is not a sheet metal body"));
    assert_eq!(s.doc.to_json(), before);
    let mut empty = session();
    assert!(refused(&mut empty, json!({"shop": "generic"})).contains("there is no sheet metal body"));
}

/// A profile that asks for holes of at least `diameter` mm (and for nothing else).
fn hole_rule_profile(diameter: f64) -> Value {
    json!({"rules": [{"id": "hole.min_diameter", "limits": [{"value": diameter, "sources": [page("a plain length")]}]}]})
}

/// Shop presets (#20113): saved from an object, from Generic's values and from a file, listed,
/// checked against by id, replaced, deleted, and kept when another design is started; none of it
/// touches the design.
#[test]
fn shop_presets_are_saved_listed_used_and_deleted() {
    let mut s = plate();
    run(&mut s, "solid.hole", json!({"position": [50, 30, T], "diameter": 6}));
    let design = s.doc.to_json();
    let listed = |s: &mut Session| run(s, "sheet.shop_presets", json!({}));
    let first = listed(&mut s);
    assert_eq!(first["built_in"], json!([{"id": "generic", "name": "Generic"}]));
    assert_eq!(first["presets"], json!([]));
    assert!(first.get("profile").is_none());
    // Saved from an object: the id is made from the name.
    let saved = run(&mut s, "sheet.save_shop_preset", json!({"name": "My Shop", "profile": hole_rule_profile(10.0)}));
    assert_eq!(saved, json!({"id": "my-shop", "name": "My Shop", "replaced": false}));
    assert_eq!(listed(&mut s)["presets"], json!([{"id": "my-shop", "name": "My Shop"}]));
    // Checked against by id, in any case: a 6 mm hole is under its 10 mm.
    for id in ["my-shop", "MY-SHOP"] {
        let reply = run(&mut s, "sheet.check_shop", json!({"shop": id}));
        assert_eq!((reply["shop"]["id"].as_str(), reply["shop"]["name"].as_str()), (Some("my-shop"), Some("My Shop")), "{reply}");
        let f = shop_findings(&reply, "hole.min_diameter");
        assert_eq!((f.len(), f[0]["limit"].as_f64(), f[0]["value"].as_f64()), (1, Some(10.0), Some(6.0)), "{reply}");
    }
    // The same id saved again replaces it, in its place.
    let again = run(&mut s, "sheet.save_shop_preset", json!({"name": "My Shop", "profile": hole_rule_profile(4.0)}));
    assert_eq!(again["replaced"], true);
    assert_eq!(listed(&mut s)["presets"].as_array().map(Vec::len), Some(1));
    assert!(shop_findings(&run(&mut s, "sheet.check_shop", json!({"shop": "my-shop"})), "hole.min_diameter").is_empty(), "a 6 mm hole meets 4 mm");
    // A preset that starts from Generic's values checks exactly as Generic does.
    let generic = run(&mut s, "sheet.shop_presets", json!({"profile": "generic"}));
    assert_eq!(generic["profile"]["name"], "Generic");
    assert!(generic["profile"].get("id").is_none(), "Generic's object has no id: a preset takes one of its own");
    let mine = run(&mut s, "sheet.save_shop_preset", json!({"name": "Mine", "profile": generic["profile"].clone()}));
    assert_eq!(mine["id"], "mine");
    let (a, b) = (run(&mut s, "sheet.check_shop", json!({"shop": "generic"})), run(&mut s, "sheet.check_shop", json!({"shop": "mine"})));
    // The same findings and the same rules checked; the notes name the shop they were read for.
    let unnamed = |r: &Value, name: &str| r["not_checked"].to_string().replace(name, "SHOP");
    assert_eq!((&a["findings"], &a["checked"], &a["dxf"]), (&b["findings"], &b["checked"], &b["dxf"]));
    assert_eq!(unnamed(&a, "Generic"), unnamed(&b, "Mine"));
    assert_eq!((b["shop"]["id"].as_str(), b["shop"]["name"].as_str()), (Some("mine"), Some("Mine")));
    // A preset's own object comes back to be edited.
    let own = run(&mut s, "sheet.shop_presets", json!({"profile": "my-shop"}));
    assert_eq!((own["profile"]["id"].as_str(), own["profile"]["name"].as_str()), (Some("my-shop"), Some("My Shop")));
    // Saved from a file, under the profile's own name.
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-shop-preset-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_default();
    let file = dir.join("acme.json");
    let mut object = hole_rule_profile(8.0);
    object["id"] = json!("acme");
    object["name"] = json!("Acme Fab");
    std::fs::write(&file, object.to_string()).unwrap_or_default();
    let from_file = run(&mut s, "sheet.save_shop_preset", json!({"path": file.to_string_lossy()}));
    assert_eq!(from_file, json!({"id": "acme", "name": "Acme Fab", "replaced": false}));
    // A call that names the file as the shop still works, beside the presets.
    let by_path = run(&mut s, "sheet.check_shop", json!({"shop": file.to_string_lossy()}));
    assert_eq!(by_path["shop"]["id"], "acme");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(s.doc.to_json(), design, "no preset command changed the design");
    // Starting another design keeps them: they are the user's, not the design's.
    run(&mut s, "file.new", json!({}));
    let ids: Vec<String> =
        listed(&mut s)["presets"].as_array().cloned().unwrap_or_default().iter().filter_map(|p| p["id"].as_str().map(str::to_string)).collect();
    assert_eq!(ids, ["my-shop", "mine", "acme"]);
    // Deleting one removes it; the others stay, and the built-in one is no preset.
    let gone = run(&mut s, "sheet.delete_shop_preset", json!({"id": "MINE"}));
    assert_eq!(gone, json!({"deleted": {"id": "mine", "name": "Mine"}}));
    assert_eq!(listed(&mut s)["presets"].as_array().map(Vec::len), Some(2));
    let refused = s.execute("sheet.check_shop", &json!({"shop": "mine"})).expect_err("deleted").to_string();
    assert!(refused.contains("is not a shop profile") && refused.contains("the presets are my-shop, acme"), "{refused}");
}

/// Input that is no profile is refused with the reason, nothing is kept, and nothing panics.
#[test]
fn a_bad_shop_preset_is_refused_with_the_reason_and_changes_nothing() {
    let mut s = plate();
    run(&mut s, "sheet.save_shop_preset", json!({"name": "Keep", "profile": hole_rule_profile(1.0)}));
    let before = run(&mut s, "sheet.shop_presets", json!({}));
    let design = s.doc.to_json();
    let refused = |s: &mut Session, cmd: &str, p: Value| s.execute(cmd, &p).expect_err(&format!("{cmd} {p} was accepted")).to_string();
    let save = |s: &mut Session, p: Value| refused(s, "sheet.save_shop_preset", p);
    let good = hole_rule_profile(2.0);
    // The built-in profile's name and id are not for a preset.
    for p in [
        json!({"name": "Generic", "profile": good.clone()}),
        json!({"name": "generic", "profile": good.clone()}),
        json!({"name": "Mine", "profile": {"id": "generic", "rules": good["rules"].clone()}}),
    ] {
        let e = save(&mut s, p.clone());
        assert!(e.contains("`generic` is the built-in profile"), "{p}: {e}");
    }
    // Names.
    assert!(save(&mut s, json!({"name": "", "profile": good.clone()})).contains("`name`"));
    assert!(save(&mut s, json!({"name": "x".repeat(65), "profile": good.clone()})).contains("`name`"));
    assert!(save(&mut s, json!({"name": "a\u{7}b", "profile": good.clone()})).contains("`name`"));
    assert!(save(&mut s, json!({"name": "???", "profile": good.clone()})).contains("no letter or digit"));
    assert!(save(&mut s, json!({"profile": good.clone()})).contains("`name`"), "no name anywhere");
    assert!(save(&mut s, json!({"name": null, "profile": good.clone()})).contains("name"));
    // What is given: one of the profile and the file.
    assert!(save(&mut s, json!({"name": "X"})).contains("give either `profile`"));
    assert!(save(&mut s, json!({"name": "X", "profile": good.clone(), "path": "/tmp/x.json"})).contains("give either `profile`"));
    assert!(save(&mut s, json!({"name": "X", "profile": null})).contains("profile"));
    assert!(save(&mut s, json!({"name": "X", "profile": "text"})).contains("profile"));
    assert!(save(&mut s, json!({"name": "X", "profile": good.clone(), "colour": 1})).contains("colour"));
    // The profile is held to the profile rules.
    assert!(save(&mut s, json!({"name": "X", "profile": {"rules": []}})).contains("1 to"));
    assert!(save(&mut s, json!({"name": "X", "profile": {"rules": 5}})).contains("the shop profile"));
    assert!(save(&mut s, json!({"name": "X", "profile": hole_rule_profile(-1.0)})).contains("hole.min_diameter"));
    assert!(save(&mut s, json!({"name": "X", "profile": {"id": "Bad Id", "rules": good["rules"].clone()}})).contains("lower case"));
    let mut insecure = good.clone();
    insecure["rules"][0]["limits"][0]["sources"][0]["url"] = json!("http://example.com");
    assert!(save(&mut s, json!({"name": "X", "profile": insecure})).contains("https://"));
    // Files: missing, not JSON, not an object.
    assert!(save(&mut s, json!({"path": "/nonexistent/shop.json"})).contains("/nonexistent/shop.json"));
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-shop-preset-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_default();
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap_or_default();
        path.to_string_lossy().to_string()
    };
    assert!(save(&mut s, json!({"path": write("text.json", "{not json")})).contains("is not JSON"));
    assert!(save(&mut s, json!({"path": write("array.json", "[1, 2]"), "name": "X"})).contains("an object"));
    let _ = std::fs::remove_dir_all(&dir);
    // Delete.
    assert!(refused(&mut s, "sheet.delete_shop_preset", json!({"id": "nobody"})).contains("is not a shop preset"));
    assert!(refused(&mut s, "sheet.delete_shop_preset", json!({"id": "generic"})).contains("the built-in profile"));
    assert!(refused(&mut s, "sheet.delete_shop_preset", json!({})).contains("id"));
    assert!(refused(&mut s, "sheet.delete_shop_preset", json!({"id": ""})).contains("is not a shop preset"));
    assert!(refused(&mut s, "sheet.shop_presets", json!({"profile": "nobody"})).contains("is not a shop profile"));
    // Nothing was kept, and nothing about the design changed.
    assert_eq!(run(&mut s, "sheet.shop_presets", json!({})), before);
    assert_eq!(s.doc.to_json(), design);
    // At most 32 presets: the 33rd is refused, and a replacement of one is not a new one.
    for n in 0..31 {
        run(&mut s, "sheet.save_shop_preset", json!({"name": format!("Shop number {n}"), "profile": good.clone()}));
    }
    assert_eq!(run(&mut s, "sheet.shop_presets", json!({}))["presets"].as_array().map(Vec::len), Some(32));
    assert!(save(&mut s, json!({"name": "One too many", "profile": good.clone()})).contains("at most 32"));
    assert_eq!(run(&mut s, "sheet.save_shop_preset", json!({"name": "Keep", "profile": good.clone()}))["replaced"], true);
    assert_eq!(run(&mut s, "sheet.shop_presets", json!({}))["presets"].as_array().map(Vec::len), Some(32));
}

/// Volume removed by a through countersunk hole of bore radius `r`, outer countersink radius `rc`,
/// included angle `angle_deg` through a flat panel `t` thick.
fn countersink_volume(r: f64, rc: f64, angle_deg: f64, t: f64) -> f64 {
    let tan_h = (angle_deg.to_radians() / 2.0).tan();
    let cs_depth = ((rc - r) / tan_h).min(t);
    let r_end = (rc - cs_depth * tan_h).max(r);
    let frustum = PI * cs_depth / 3.0 * (rc * rc + rc * r_end + r_end * r_end);
    let bore = PI * r * r * (t - cs_depth).max(0.0);
    frustum + bore
}

/// #22051: a countersunk hole on a bent 2 mm contour flange (created directly or edited from a
/// plain hole via `timeline.edit`) keeps its conical countersink in 3D, places its bore circle in
/// the flat pattern and DXF, survives Unfold / Refold, and lets later holes cut the same or other
/// panels cleanly.
#[test]
fn a_countersunk_hole_on_a_bent_sheet_and_timeline_edit_keep_its_cone_and_flat() {
    let mut s = session();
    rule(&mut s, "Test", T, 0.44, 2.0, 0.5);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [60.0, 0.0], [60.0, 30.0]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "contour", "sketch": "Profile", "curves": ["l1", "l2"], "distance": 40, "body_name": "Plate"}));
    let v0 = exact_volume(&s);
    // Start with a plain hole on the first leg, then edit it to a 120 deg countersink.
    run(&mut s, "solid.hole", json!({"position": [20, 0, 20], "diameter": 4.1, "name": "RivetHoles"}));
    run(
        &mut s,
        "timeline.edit",
        json!({
            "feature": "RivetHoles",
            "set": {"diameter": "3.35", "hole": {"type": "countersink", "cs_diameter": "7.85", "cs_angle": "120 deg"}}
        }),
    );
    let (r, rc) = (3.35 / 2.0, 7.85 / 2.0);
    let want = v0 - countersink_volume(r, rc, 120.0, T);
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - r).abs() < 1e-6, "flat circles: {circles:?}");
    assert!(pockets(&mut s).is_empty(), "countersink is not a flat-bottomed pocket");
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert!(dxf.contains("CIRCLE"), "flat DXF carries the through-hole circle");
    // Unfold and refold preserve the 3D countersink.
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "after refold: {} vs {want}", exact_volume(&s));
    // A later plain hole on the same panel and another on the second leg keep the countersink.
    run(&mut s, "solid.hole", json!({"position": [40, 0, 20], "diameter": 4.0}));
    run(&mut s, "solid.hole", json!({"position": [60, 18, 20], "diameter": 5.0}));
    let want2 = want - PI * (2.0 * 2.0 + 2.5 * 2.5) * T;
    assert!((exact_volume(&s) - want2).abs() < 1e-6 * want2, "after later holes: {} vs {want2}", exact_volume(&s));
    let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert!(
        radii.len() == 3 && (radii[0] - r).abs() < 1e-6 && (radii[1] - 2.0).abs() < 1e-6 && (radii[2] - 2.5).abs() < 1e-6,
        "flat radii: {radii:?}"
    );
}

/// A full-thickness countersink (`cs_depth > T`, leaving a frustum from `rc` to `rc - T tan(half)`)
/// and a countersink drilled from the far face both keep their exact 3D cones and flat circles.
#[test]
fn a_countersunk_hole_deeper_than_the_sheet_and_from_the_far_face_stay_exact() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v0 = exact_volume(&s);
    // 90 deg countersink: cs_depth = (3.925 - 1.675) / tan(45 deg) = 2.25 > T = 2.0 -> exit radius 1.925.
    run(&mut s, "solid.hole", json!({"position": [30, 30, T], "type": "countersink", "diameter": 3.35, "cs_diameter": 7.85, "cs_angle": "90 deg"}));
    // Countersink from the far face (z = 0, drilling +Z): cs_depth = (3.5 - 2.0) / tan(45 deg) = 1.5 < T.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [70, 30, 0], "direction": [0, 0, 1], "type": "countersink", "diameter": 4, "cs_diameter": 7, "cs_angle": "90 deg"}),
    );
    let want = v0 - countersink_volume(1.675, 3.925, 90.0, T) - countersink_volume(2.0, 3.5, 90.0, T);
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 2 && (radii[0] - 1.925).abs() < 1e-6 && (radii[1] - 2.0).abs() < 1e-6, "flat radii: {radii:?}");
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "after refold: {} vs {want}", exact_volume(&s));
    // Verify the far-face countersink at (70, 30) opens on the far face (z = 0) and stays solid
    // near the near face (z = T) at radius 3 mm (between bore radius 2 mm and outer radius 3.5 mm).
    let st = s.model.state();
    let body = &st.bodies.iter().find(|b| b.name == "Plate").expect("Plate").body;
    assert_eq!(body.classify_point(Vec3::new(73.0, 30.0, 0.25)).expect("classify far"), solidcraft_kernel::PointClass::Outside);
    assert_eq!(body.classify_point(Vec3::new(73.0, 30.0, 1.75)).expect("classify near"), solidcraft_kernel::PointClass::Inside);
}

/// A countersunk hole drilled into a flange while the sheet is unfolded folds cleanly with its
/// panel on `sheet.refold`.
#[test]
fn a_countersunk_hole_cut_while_unfolded_folds_with_its_panel() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, T]], "height": 20}));
    let v0 = exact_volume(&s);
    run(&mut s, "sheet.unfold", json!({}));
    // Unfolded, the flange leg lies in y ∈ [-16.524, -0.524], x ∈ [0, 100], top at z = T.
    run(&mut s, "solid.hole", json!({"position": [50, -9, T], "type": "countersink", "diameter": 4, "cs_diameter": 7, "cs_angle": "90 deg"}));
    run(&mut s, "sheet.refold", json!({}));
    let want = v0 - countersink_volume(2.0, 3.5, 90.0, T);
    assert!((exact_volume(&s) - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 2.0).abs() < 1e-6, "flat circles: {circles:?}");
}

/// A countersunk hole whose cone reaches into a bend zone is still refused, leaving the sheet
/// unchanged.
#[test]
fn a_countersunk_hole_across_a_bend_is_refused() {
    let mut s = wide_bend();
    let v = exact_volume(&s);
    // The plate's tangent line into the R 10 bend lies at y = 12; a 8 mm countersink centered at
    // y = 12.5 reaches to y = 8.5, well into the bend.
    let e = s
        .execute("solid.hole", &json!({"position": [50, 12.5, T], "type": "countersink", "diameter": 4, "cs_diameter": 8, "cs_angle": "90 deg"}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("not square to the sheet") || e.contains("don't run through"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-9 * v, "the sheet changed");
}

/// Adding a flange whose bend zone reaches an existing countersink's outer cone is refused (even
/// when the through-bore itself stays clear of the bend), leaving the sheet unchanged.
#[test]
fn a_flange_whose_bend_zone_reaches_an_existing_countersink_is_refused() {
    let mut s = plate();
    // Bend setback for R = 2, T = 2 at 90 deg is 4 mm (y <= 4). Bore radius 1.5 mm at y = 6.2 stays
    // clear (y >= 4.7), while the 6 mm countersink cone reaches to y = 3.2, inside the bend zone.
    run(&mut s, "solid.hole", json!({"position": [50, 6.2, T], "type": "countersink", "diameter": 3, "cs_diameter": 6, "cs_angle": "90 deg"}));
    let v = exact_volume(&s);
    let e = s
        .execute("sheet.flange", &json!({"edges": [[50, 0, T]], "height": 20}))
        .expect_err("flange whose bend zone overlaps an existing countersink must be refused")
        .to_string();
    assert!(e.contains("bend zone"), "{e}");
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "sheet unchanged: {} vs {v}", exact_volume(&s));
    // A flange on the opposite edge stays clear of the countersink and succeeds.
    run(&mut s, "sheet.flange", json!({"edges": [[50, 60, T]], "height": 20}));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 1.5).abs() < 1e-6, "flat circles: {circles:?}");
}

/// Two overlapping countersinks from opposite faces whose combined cone depth exceeds the sheet
/// thickness open the flat pattern where they break through, while keeping material where the
/// overlap does not break through and around each single cone.
#[test]
fn overlapping_countersinks_from_opposite_faces_open_the_flat_where_they_break_through() {
    use solidcraft_geom::prelude::*;
    let mut s = plate();
    // Two 90 deg countersinks (bore r = 2.0, outer R = 3.5, depth = 1.5) 4.8 mm apart from opposite
    // faces of a 2.0 mm sheet: at the midpoint (50, 30) each removes 1.1 mm (combined 2.2 > 2.0);
    // at (50, 31) each removes 0.9 mm (combined 1.8 < 2.0, leaving a 0.2 mm web).
    run(&mut s, "solid.hole", json!({"position": [47.6, 30, T], "type": "countersink", "diameter": 4, "cs_diameter": 7, "cs_angle": "90 deg"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [52.4, 30, 0], "direction": [0, 0, 1], "type": "countersink", "diameter": 4, "cs_diameter": 7, "cs_angle": "90 deg"}),
    );
    let v = exact_volume(&s);
    let st = s.model.state();
    let body = &st.bodies.iter().find(|b| b.name == "Plate").expect("Plate").body;
    assert_eq!(body.classify_point(Vec3::new(50.0, 30.0, 1.0)).expect("classify midpoint"), solidcraft_kernel::PointClass::Outside);
    assert_eq!(body.classify_point(Vec3::new(50.0, 31.0, 1.0)).expect("classify web"), solidcraft_kernel::PointClass::Inside);
    let sk = &s.model.state().surface_sheets[0];
    let in_flat = |x: f64, y: f64| {
        let q = sk.flat.inverse().point(Vec3::new(x, y, T));
        let p = Vec2::new(q.x, q.y);
        sk.regions.iter().any(|r| r.contains(p))
    };
    assert!(!in_flat(50.0, 30.0), "midpoint where opposing cones break through must be open in the flat");
    assert!(in_flat(50.0, 31.0), "overlap web where combined cone depth < T must stay solid in the flat");
    assert!(in_flat(45.0, 30.0), "single-cone annulus away from the opposing hole must stay solid in the flat");
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1), "bores and breakthrough merge into one cutout");
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "after refold: {} vs {v}", exact_volume(&s));
}

/// Cuts through a flat flange of a sheet with mitered tear corners (ruled B-spline bend-end faces)
/// continue to succeed when shortening the sheet shifts its bounding-box centre past 1000 mm from
/// the world origin (triggering the boolean's temporary origin recentering and last-bit rounding on
/// untouched spline faces), while a genuine slanted cut across a bend reaching the sheet edge is
/// still refused.
#[test]
fn cuts_on_a_tear_corner_sheet_far_from_origin_succeed_and_slant_across_bend_is_refused() {
    let mut s = session();
    run(&mut s, "parameters.add", json!({"name": "web_len", "expression": "300"}));
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"action": "create", "name": "TearCorner", "thickness": T, "k_factor": 0.5, "bend_radius": 2.0, "gap": 0.1, "corner_relief_shape": "tear"}),
    );
    run(&mut s, "solid.box", json!({"corner": [-1140, 0, 0], "length": "web_len", "width": 60, "height": T, "body_name": "Plate"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [-1100, 30, T], "rule": "TearCorner"}));
    run(&mut s, "sheet.flange", json!({"edges": [[-1100, 0, T], [-1140, 30, T]], "height": 25}));

    // At web_len = 300 the box centre is around x = -990 (|centre| < 1000 mm).
    let hole = run(
        &mut s,
        "solid.hole",
        json!({"position": [-1140, 45, 15], "direction": [1, 0, 0], "type": "countersink", "diameter": 4, "cs_diameter": 6, "cs_angle": "90 deg"}),
    );
    let hole_id = hole["feature"].as_u64().expect("hole feature id");
    let cyl = run(&mut s, "solid.cylinder", json!({"base": [-1141, 25, 15], "axis": [1, 0, 0], "radius": 2.5, "height": 5, "operation": "cut"}));
    let cyl_id = cyl["feature"].as_u64().expect("cylinder feature id");

    // Shortening web_len to 260 moves the box centre past |centre| = 1000 mm (x ≈ -1010): the
    // boolean translates operands to the origin and back, rounding untouched B-spline bend-end
    // faces by a few ULPs. Both mid-flange cuts must still rebuild cleanly with a valid flat.
    run(&mut s, "parameters.change", json!({"name": "web_len", "expression": "260"}));
    let hole_res = s.model.result(hole_id).cloned().expect("hole evaluated");
    assert!(hole_res.error.is_none(), "hole failed after shortening: {:?}", hole_res.error);
    let cyl_res = s.model.result(cyl_id).cloned().expect("cylinder cut evaluated");
    assert!(cyl_res.error.is_none(), "cylinder cut failed after shortening: {:?}", cyl_res.error);

    let fp = flat(&mut s);
    assert_eq!(fp["bends"].as_array().map(Vec::len), Some(2), "{fp}");
    let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 2 && (radii[0] - 2.0).abs() < 1e-6 && (radii[1] - 2.5).abs() < 1e-6, "flat circles: {radii:?}");

    let v = exact_volume(&s);
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "after refold: {} vs {v}", exact_volume(&s));

    // A genuine slanted cut across the bend reaching the sheet edge must still be refused.
    let err = s
        .execute("solid.cylinder", &json!({"base": [-1142, 4, 2], "axis": [1, 1, 1], "radius": 4.0, "height": 20, "operation": "cut"}))
        .expect_err("slanted cut reaching bend edge must still be refused")
        .to_string();
    assert!(err.contains("not supported yet at a slant, on a roll or across a bend"), "{err}");
    assert!((exact_volume(&s) - v).abs() < 1e-6 * v, "sheet changed after refused cut: {} vs {v}", exact_volume(&s));
}

/// Issue #23743's part: a 1.6 mm rule (R 1, K 0.48), a 100 x 80 plate, a 60 mm wall on its x = 100
/// edge and an 8 mm lip on the wall's top; two 15 x 5 slots 10 mm up, cut symmetric 300 mm from a
/// plane through the origin square to the X axis but for a tilt, through the wall. Tilted by
/// 1e-7 to 2e-5 rad, the slots' walls move less across the thickness than the cut's outline is
/// joined within: the wall takes the slots as cut-outs, as from the square plane, 2 x (15 x 5 +
/// pi 2.5²) x 1.6 = 302.832 mm³ from 21229.423.
#[test]
fn slots_cut_from_a_plane_a_hair_off_square_go_through_the_wall_as_from_a_square_one() {
    for tilt in [0.0, 1e-7, 1e-6, 1e-5, 2e-5] {
        let mut s = session();
        run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "1.6 mm", "k_factor": 0.48, "bend_radius": "1 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 80]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut s, "sheet.flange", json!({"edges": [[100, 40, 0]], "height": "60 mm", "angle": "90 deg", "position": "outside", "flip": true}));
        run(&mut s, "sheet.flange", json!({"edges": [[101.8, 40, 60]], "height": "8 mm", "angle": "90 deg", "position": "inside"}));
        assert!((volume(&mut s) - 21229.423).abs() < 1e-3, "{}", volume(&mut s));
        let plane = json!({"origin": [0, 0, 0], "x_dir": [-2.0 * tilt, 1.0, -tilt], "y_dir": [-tilt, -2.0 * tilt, 1.0]});
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "Slots"}));
        for (a, b) in [(20.0, 35.0), (45.0, 60.0)] {
            run(&mut s, "sketch.line", json!({"points": [[a, 10.0], [b, 10.0]]}));
            run(&mut s, "sketch.arc.center_point", json!({"center": [b, 12.5], "start": [b, 10.0], "end": [b, 15.0]}));
            run(&mut s, "sketch.line", json!({"points": [[b, 15.0], [a, 15.0]]}));
            run(&mut s, "sketch.arc.center_point", json!({"center": [a, 12.5], "start": [a, 15.0], "end": [a, 10.0]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Slots", "distance": "300 mm", "direction": "symmetric", "operation": "cut"}));
        assert!((volume(&mut s) - 20926.591).abs() < 1e-3, "tilt {tilt}: {}", volume(&mut s));
        assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(2), "tilt {tilt}");
    }
}

/// #23744: an R8 corner round whose arc runs tangent a hair inside the plate's edge leaves a step
/// that short along the edge. Where the step was shorter than half the sewn body's tolerance
/// (1.2e-4 mm here, so from about 2e-5 to 6e-5 mm), SMLib's check refused the cut; a plain solid
/// plate took it. The corner is rounded at every offset, and the body takes a later hole.
#[test]
fn a_corner_round_tangent_a_hair_inside_the_edge_cuts_and_takes_a_later_hole() {
    for d in [1e-5, 3e-5, 5e-5, 6e-5, 1e-4] {
        let mut s = Session::default();
        s.set_validation(solidcraft_kernel::Validation::EachFeature);
        run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "1.6 mm", "k_factor": 0.48, "bend_radius": "1 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        let c = 8.0 + d;
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Corner"}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [c, 8.3], "start": [d, 8.3], "end": [c, 0.3]}));
        run(&mut s, "sketch.line", json!({"points": [[c, 0.3], [c, -8.0], [-8.0, -8.0], [-8.0, 8.3], [d, 8.3]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Corner", "distance": "5 mm", "direction": "symmetric", "operation": "cut"}));
        let round = 9600.0 - (c * 8.3 - PI * 16.0) * 1.6;
        assert!((volume(&mut s) - round).abs() < 1e-3, "d {d}: {} vs {round}", volume(&mut s));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center": [50, 30], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": "5 mm", "direction": "symmetric", "operation": "cut"}));
        assert!((volume(&mut s) - (round - PI * 9.0 * 1.6)).abs() < 1e-3, "d {d}: {}", volume(&mut s));
        assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1), "d {d}");
    }
}

/// #19690: a 1 mm sheet whose outline is a closed spline about 1000 mm across has a notch whose
/// wall passes 0.00002 mm from the point where the spline closes. The notch leaves an edge of
/// about 1.8e-5 mm there, finer than the sheet body's own tolerance (its size times 1e-7, about
/// 7.9e-5 mm). Reading a later cut back onto the panel split that edge off the panel's outline
/// as a loop of its own, and the planar face builder refused it ("planar regions: solidcore
/// failed (status 1001)"). The sheet is folded, and three holes 0.4 mm deep, of radius 0.2 mm,
/// each take a pocket of pi 0.2^2 0.4 from the flat panel; moving the body keeps its volume.
#[test]
fn holes_in_a_folded_spline_sheet_with_a_notch_a_hair_from_its_seam_are_cut() {
    let part = |s: &Session| {
        let st = s.model.state();
        st.bodies.iter().find(|b| b.name == "Part").map_or(f64::NAN, |b| solidcraft_kernel::measure_mass(&b.body).map_or(f64::NAN, |m| m.volume))
    };
    let mut s = session();
    run(&mut s, "sheet.manage_rules", json!({"name": "Stock", "thickness": "1.0 mm", "k_factor": 0.44, "bend_radius": "1.0 mm", "active": true}));
    run(&mut s, "sketch.create", json!({"name": "Base", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    let outline = json!([[500.0, 0.0], [379.0, 75.7], [0.0, 90.0], [-379.0, 75.7], [-500.0, 0.0], [-329.0, -65.7], [-0.0, -110.0], [329.0, -65.7]]);
    run(&mut s, "sketch.spline.fit_point", json!({"periodic": true, "points": outline}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Part"}));
    // the notch's circle passes 0.00002 mm clear of the spline's seam at (500, 0)
    let notch = json!({"radius": 0.24, "height": 0.5, "base": [499.97444631152314, 0.2386534453952397, 0.5], "axis": "Z", "operation": "cut", "targets": ["Part"]});
    run(&mut s, "solid.cylinder", notch);
    run(&mut s, "sheet.fold", json!({"points": [[200.0, -200.0, 1.0], [200.0, 200.0, 1.0]], "angle": "90 deg", "radius": "1.0 mm"}));
    let folded = part(&s);
    let pocket = PI * 0.2 * 0.2 * 0.4;
    let hole =
        json!({"radius": 0.2, "height": 0.4, "base": [-300.0, -0.6, 0.6], "axis": "Z", "operation": "cut", "targets": ["Part"], "name": "Hole1"});
    run(&mut s, "solid.cylinder", hole);
    let one = folded - pocket;
    assert!((part(&s) - one).abs() < 1e-6, "{} vs {one}", part(&s));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [0.0, 1.0, 0.0], "count1": 3, "spacing1": 0.6}));
    let three = folded - 3.0 * pocket;
    assert!((part(&s) - three).abs() < 1e-6, "{} vs {three}", part(&s));
    run(&mut s, "solid.move", json!({"bodies": ["Part"], "axis": [1.0, 0.0, 0.0], "angle": "17 deg", "origin": [0.0, 0.0, 0.0]}));
    run(&mut s, "solid.move", json!({"bodies": ["Part"], "axis": [0.0, 0.0, 1.0], "angle": "31 deg", "origin": [0.0, 0.0, 0.0]}));
    run(&mut s, "solid.move", json!({"bodies": ["Part"], "translate": [10000.0, 0.0, 0.0]}));
    assert!((part(&s) - three).abs() < 1e-6, "moved: {} vs {three}", part(&s));
}

/// #22817: a small blind hole drilled into a flat 60 x 40 x 1.5 sheet is a pocket of its flat.
/// The pocket's floor fills the hole in the face it is drilled from: the same circle, one of the
/// two a rounding larger. Where the floor came out the smaller, the sheet took the two for faces
/// apart and refused the cut ("the holes take all the material"). The first nine rows are the
/// sizes and places the issue found refused, drilled from the top; two the issue found built,
/// where the rounding goes the other way; two drilled from the bottom face.
#[test]
fn a_blind_hole_whose_floor_fills_its_rim_is_a_pocket_of_the_flat() {
    let t = 1.5;
    for (center, r, depth, top) in [
        ([0.0, 0.0], 0.3, 0.6, true),
        ([0.0, 0.0], 0.3, 0.3, true),
        ([0.0, 0.0], 0.3, 0.2, true),
        ([0.0, 0.0], 0.3, 0.15, true),
        ([0.0, 0.0], 0.3, 0.1, true),
        ([0.0, 0.0], 0.15, 0.6, true),
        ([5.0, 3.0], 0.1, 0.6, true),
        ([5.0, 3.0], 0.9, 0.6, true),
        ([-18.0, -0.9], 0.3, 0.6, true),
        ([0.0, 0.0], 0.3, 0.4, true),
        ([5.0, 3.0], 0.3, 0.6, true),
        ([0.0, 0.0], 0.3, 0.6, false),
        ([-18.0, -0.9], 0.3, 0.6, false),
    ] {
        let mut s = session();
        run(&mut s, "sheet.manage_rules", json!({"name": "Stock", "thickness": "1.5 mm", "k_factor": 0.44, "bend_radius": "1.5 mm", "active": true}));
        run(&mut s, "sketch.create", json!({"name": "Base", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-30, -20], "p1": [30, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "Part"}));
        let base = [center[0], center[1], if top { t - depth } else { 0.0 }];
        let hole = json!({"radius": r, "height": depth, "base": base, "axis": "Z", "operation": "cut", "targets": ["Part"], "name": "Hole1"});
        let case = format!("centre {center:?}, radius {r}, depth {depth}, from the top {top}");
        if let Err(e) = s.execute("solid.cylinder", &hole) {
            panic!("{case}: {e}");
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "{case}: {m}");
        // The sheet less the hole. The bound is far above the rounding of the volume integral and
        // far below the smallest hole here (0.0188 mm³).
        let want = 60.0 * 40.0 * t - PI * r * r * depth;
        assert!((volume(&mut s) - want).abs() < 1e-9 * want, "{case}: {} vs {want}", volume(&mut s));
        let p = pockets(&mut s);
        assert!(
            p.len() == 1
                && p[0]["side"] == (if top { "top" } else { "bottom" })
                && (p[0]["depth_mm"].as_f64().unwrap_or(f64::NAN) - depth).abs() < 1e-9
                && p[0]["cutouts"].as_array().is_some_and(Vec::is_empty),
            "{case}: {p:?}"
        );
        assert!(flat_circles(&mut s).is_empty(), "{case}");
        // The pocket is the hole's circle where the hole is: its outline (a polyline whose
        // corners lie on the circle, no more than 1e-3 from it between them) round its box's
        // centre, which lies as far from the flat's centre along each side of the flat as the
        // hole from the sheet's (the flat may lie turned or seen from its other face).
        let (lo, hi) = pocket_box(&p[0]);
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let outline: Vec<[f64; 2]> =
            p[0]["outline"].as_array().into_iter().flatten().filter_map(|q| Some([q[0].as_f64()?, q[1].as_f64()?])).collect();
        assert!(!outline.is_empty() && outline.iter().all(|q| ((q[0] - c[0]).hypot(q[1] - c[1]) - r).abs() < 2e-3), "{case}: {outline:?}");
        let corners: Vec<[f64; 2]> = flat(&mut s)["outline"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(|q| Some([q[0].as_f64()?, q[1].as_f64()?]))
            .collect();
        let mid = |i: usize| (corners.iter().map(|q| q[i]).fold(f64::MAX, f64::min) + corners.iter().map(|q| q[i]).fold(f64::MIN, f64::max)) / 2.0;
        assert!(
            ((c[0] - mid(0)).abs() - center[0].abs()).abs() < 2e-3 && ((c[1] - mid(1)).abs() - center[1].abs()).abs() < 2e-3,
            "{case}: pocket at {c:?}, flat's centre at {:?}",
            [mid(0), mid(1)]
        );
    }
}
