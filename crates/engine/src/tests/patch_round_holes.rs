use super::*;
use cad_geom::det::DetMath;

/// A square 200 wide with the middle of one side `out` out and `up` up, times `size`, about `at`.
fn pulled_loop(up: f64, out: f64, size: f64, at: [f64; 3]) -> Vec<[f64; 3]> {
    [[-100.0, -100.0, 0.0], [0.0, -100.0 - out, up], [100.0, -100.0, 0.0], [100.0, 100.0, 0.0], [-100.0, 100.0, 0.0]]
        .map(|p| [0, 1, 2].map(|d| p[d] * size + at[d]))
        .to_vec()
}

/// The lines round a loop of corners.
fn lines_round(corners: &[[f64; 3]]) -> Vec<Vec<[f64; 3]>> {
    (0..corners.len()).map(|k| vec![corners[k], corners[(k + 1) % corners.len()]]).collect()
}

/// The points `z` higher.
fn raised(points: &[[f64; 3]], z: f64) -> Vec<[f64; 3]> {
    points.iter().map(|p| [p[0], p[1], p[2] + z]).collect()
}

/// The loop of `sides` drawn as `P` and its copy `up` higher as `Q`, a side of two points a line and
/// one of more a spline through them, and walls `W` lofted between them.
fn walls_over(s: &mut Session, sides: &[Vec<[f64; 3]>], up: f64) {
    let curves: Vec<String> = (1..=sides.len()).map(|k| format!("w{k}")).collect();
    for (name, z) in [("P", 0.0), ("Q", up)] {
        run(s, "sketch.create3d", json!({"name": name}));
        for side in sides {
            run(s, if side.len() == 2 { "sketch.line3d" } else { "sketch.spline3d" }, json!({"points": raised(side, z)}));
        }
        run(s, "sketch.finish", json!({}));
    }
    run(s, "surface.loft", json!({"sections": [{"sketch": "P", "curves": curves}, {"sketch": "Q", "curves": curves}], "body_name": "W"}));
}

/// [`walls_over`], and a patch `E` over the lower loop and `T` over the upper one, with `extra`
/// parameters.
fn walls_and_patches(s: &mut Session, sides: &[Vec<[f64; 3]>], up: f64, extra: &Value) {
    walls_over(s, sides, up);
    let middle = |side: &Vec<[f64; 3]>| match side[..] {
        [a, b] => [0, 1, 2].map(|d| 0.5 * (a[d] + b[d])),
        _ => side[side.len() / 2],
    };
    for (name, z) in [("T", up), ("E", 0.0)] {
        let picks = raised(&sides.iter().map(middle).collect::<Vec<_>>(), z);
        let mut p = json!({"body": "W", "edges": picks, "body_name": name});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(s, "surface.patch", p);
    }
}

/// What a patch said of running out past its loop.
fn told_past(s: &Session) -> Option<String> {
    s.model.results.iter().filter_map(|r| r.warning.clone()).find(|w| w.contains("mm past its loop"))
}

/// The faces of `name` and its lowest and highest z.
fn faces_and_heights(s: &mut Session, name: &str) -> (usize, [f64; 2]) {
    let body = s.world_state().unwrap().body(name).unwrap().body.clone();
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let z = mesh.positions.iter().fold([f64::MAX, f64::MIN], |[l, h], p| [l.min(p.z), h.max(p.z)]);
    (body.face_count(), z)
}

/// A corner nearly straight from above and bent in height forced a steep slope on the one smooth
/// sheet of a patch, which 0.75.0 carried to z = -98.3 under a loop from 0 to 20 (#42569). The
/// patch is five patches about a centre now, within the loop's heights, at a hundredth and a
/// hundred times the size and far from the origin too. Its copy 30 higher closes the walls to the plan
/// area times 30: `(200^2 + 200 * 2 / 2) * 30` = 1206000.
#[test]
fn a_patch_over_a_corner_nearly_straight_from_above_stays_in_its_loops_heights() {
    for (size, at) in [(1.0, [0.0; 3]), (0.01, [0.0; 3]), (100.0, [0.0; 3]), (1.0, [5000.0, -7000.0, 3000.0])] {
        let mut s = Session::default();
        walls_and_patches(&mut s, &lines_round(&pulled_loop(20.0, 2.0, size, at)), 30.0 * size, &json!({}));
        assert_eq!(told_past(&s), None);
        let (faces, [low, high]) = faces_and_heights(&mut s, "E");
        assert_eq!(faces, 5, "times {size} at {at:?}");
        let share = [(low - at[2]) / size, (high - at[2]) / size];
        assert!(share[0] > -0.02 && share[1] < 20.02, "times {size} at {at:?}: {share:?}");
        run(&mut s, "surface.stitch", json!({"bodies": ["W", "E", "T"]}));
        let want = 1_206_000.0 * size * size * size;
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-6, "times {size} at {at:?}: {got} against {want}");
    }
}

/// What comes next works on the five patches. A sheet of area `A` thickened by `t` to one side and
/// to the other has the volumes `t A +- t^2 M + t^3 K / 3` (Steiner; `M` and `K` its whole mean and
/// Gauss curvature), so their mean is `t A` but for the last term, 9 K for 3 mm: `K` is minus what
/// the sheet's normals sweep of the unit sphere, under 0.5 here, so within 5 mm^3 of 121311. An offset
/// keeps the five faces, and a round of the closed solid's rims takes a little off.
#[test]
fn a_patch_about_a_centre_thickens_offsets_and_takes_a_round() {
    let sheet = |then: &str, p: Value| {
        let mut s = Session::default();
        walls_and_patches(&mut s, &lines_round(&pulled_loop(20.0, 2.0, 1.0, [0.0; 3])), 30.0, &json!({}));
        let area = solidcraft_kernel::measure(&s.world_state().unwrap().body("E").unwrap().body).unwrap().area;
        run(&mut s, then, p);
        (s, area)
    };
    let thick = [3, -3].map(|t| {
        let (s, area) = sheet("surface.thicken", json!({"bodies": ["E"], "thickness": t, "body_name": "P"}));
        (solidcraft_kernel::measure(&s.world_state().unwrap().body("P").unwrap().body).unwrap().volume, area)
    });
    let mean = 0.5 * (thick[0].0 + thick[1].0);
    assert!((mean - 3.0 * thick[0].1).abs() < 5.0, "{thick:?}");
    // 0.03 of the way from each corner to the corners' mean, (0, -20.4, 4), lies by its own patch.
    let corners = pulled_loop(20.0, 2.0, 1.0, [0.0; 3]);
    let faces: Vec<[f64; 3]> = corners.iter().map(|p| [0.97 * p[0], 0.97 * p[1] - 0.612, 0.97 * p[2] + 0.12]).collect();
    let (mut s, _) = sheet("surface.offset", json!({"body": "E", "faces": faces, "distance": 1, "body_name": "O"}));
    assert_eq!(faces_and_heights(&mut s, "O").0, 5);
    let (mut s, _) = sheet("surface.stitch", json!({"bodies": ["W", "E", "T"]}));
    let along = |k: usize, f: f64| [0, 1, 2].map(|d| corners[k][d] + (corners[(k + 1) % 5][d] - corners[k][d]) * f);
    let rim: Vec<[f64; 3]> = (0..5).flat_map(|k| [along(k, 0.25), along(k, 0.75)]).collect();
    run(&mut s, "solid.fillet", json!({"edges": rim, "radius": 0.5}));
    // At most r^2 off each of the rim's 5 edges, 3 * 200 + 2 * sqrt(100^2 + 2^2 + 20^2) = 804 mm long together.
    let left = volume(&mut s);
    assert!(left < 1_206_000.0 && left > 1_206_000.0 - 0.25 * 804.0, "{left}");
}

/// A crown is taken by one smooth sheet only, so there the patch still runs out, and says how far;
/// a middle pulled 80 out forces a slope of 0.25 only, and keeps its one face without a word.
#[test]
fn a_patch_that_still_leaves_its_loop_says_so() {
    let mut s = Session::default();
    walls_and_patches(&mut s, &lines_round(&pulled_loop(20.0, 2.0, 1.0, [0.0; 3])), 30.0, &json!({"crown": 0.1}));
    let (faces, [low, _]) = faces_and_heights(&mut s, "E");
    assert!(faces == 1 && low < -20.0, "{faces} faces, lowest {low}");
    assert!(told_past(&s).is_some());
    let mut s = Session::default();
    walls_and_patches(&mut s, &lines_round(&pulled_loop(20.0, 80.0, 1.0, [0.0; 3])), 30.0, &json!({}));
    assert_eq!(faces_and_heights(&mut s, "E").0, 1);
    assert_eq!(told_past(&s), None);
}

/// Corners add up: one middle 21 out and 20 up lifts the sheet little, but with all four sides
/// drawn so 0.75.0's one face went to z = -19.4 under a loop from 0 to 20. The walls hold the plan
/// area times 30, `(200^2 + 4 * 200 * 21 / 2) * 30` = 1452000.
#[test]
fn a_patch_over_several_leaning_corners_stays_in_its_loops_heights() {
    let mut s = Session::default();
    let corners = [[-100, -100, 0], [0, -121, 20], [100, -100, 0], [121, 0, 20], [100, 100, 0], [0, 121, 20], [-100, 100, 0], [-121, 0, 20]]
        .map(|p| p.map(f64::from));
    walls_and_patches(&mut s, &lines_round(&corners), 30.0, &json!({}));
    let (faces, [low, high]) = faces_and_heights(&mut s, "E");
    assert!(faces == 8 && low > -0.02 && high < 20.02, "{faces} faces, {low}..{high}");
    assert_eq!(told_past(&s), None);
    run(&mut s, "surface.stitch", json!({"bodies": ["W", "E", "T"]}));
    assert!(rel(volume(&mut s), 1_452_000.0) < 1e-6);
}

/// A patch that stays by its loop keeps its one face, however steep a corner is. The round opening
/// of radius 100 on z = 10 cos 2a has ridges at its five joints, 0.02 steep either way and hardly
/// any bend from above; it runs from -10.471 to 10, and its sheet from -10.482. The square with a middle 2 out and
/// 0.001 up has a sheet 0.014 off, a tilt of 0.005 degrees over the 156 mm from the middle of the loop's
/// points to its far corners: under the 0.05 degrees at which two patches count as smooth. At 0.05 up it
/// is 0.65, or 0.24 degrees.
#[test]
fn a_patch_that_stays_by_its_loop_keeps_its_one_face() {
    let side = |k: usize| -> Vec<[f64; 3]> {
        (0..9)
            .map(|i| {
                let t = f64::from(i) / 8.0;
                let a = std::f64::consts::TAU * (k as f64 + t) / 5.0;
                let d = t * (1.0 - t) * std::f64::consts::TAU * 20.0;
                let r = 100.0 - 0.002 * d;
                [r * a.det_cos(), r * a.det_sin(), 10.0 * (2.0 * a).det_cos() - 0.02 * d]
            })
            .collect()
    };
    let nearly_flat = |up: f64| lines_round(&pulled_loop(up, 2.0, 1.0, [0.0; 3]));
    for (what, sides, faces) in [("round", (0..5).map(side).collect(), 1), ("0.001 up", nearly_flat(0.001), 1), ("0.05 up", nearly_flat(0.05), 5)] {
        let mut s = Session::default();
        walls_and_patches(&mut s, &sides, 30.0, &json!({}));
        assert_eq!(faces_and_heights(&mut s, "E").0, faces, "{what}");
        assert_eq!(told_past(&s), None, "{what}");
    }
}

/// Shallow loops on short walls, which no height field follows closely enough, were filled by bilinear
/// patches in 0.75.0: the same five faces of the same area as there.
#[test]
fn patches_that_0_75_0_built_on_shallow_loops_are_the_same() {
    for (up, out, area) in [(3.0, 1.0, 40_105.412), (2.0, 0.5, 40_052.436)] {
        let mut s = Session::default();
        walls_and_patches(&mut s, &lines_round(&pulled_loop(up, out, 1.0, [0.0; 3])), 30.0, &json!({}));
        let body = s.world_state().unwrap().body("E").unwrap().body.clone();
        let got = solidcraft_kernel::measure(&body).unwrap().area;
        assert!(body.face_count() == 5 && (got - area).abs() < 2e-3, "{up} up, {out} out: {got}, not {area}");
    }
}

/// Where the general fill refuses the loop, the patch is still built as one face and says how far it
/// runs out, with no advice that wouldn't work there. A bump 10 wide in one side, 0.5 up and 0.1
/// out: its patches fold. A side in 13 pieces on a slight arc: 17 edges, over the 16 it takes.
#[test]
fn a_patch_whose_loop_the_general_fill_refuses_keeps_its_one_face_and_says_so() {
    let bump = vec![
        [-100.0, -100.0, 0.0],
        [-5.0, -100.0, 0.0],
        [0.0, -100.1, 0.5],
        [5.0, -100.0, 0.0],
        [100.0, -100.0, 0.0],
        [100.0, 100.0, 40.0],
        [-100.0, 100.0, 0.0],
    ];
    let mut pieces = vec![[-100.0, -100.0, 0.0], [0.0, -102.0, 20.0]];
    pieces.push([100.0, -100.0, 0.0]);
    pieces.extend((0..14).map(|i| 1.0 - f64::from(i) / 6.5).map(|x| [100.0 * x, 100.0 + 5.0 * (1.0 - x * x), 0.0]));
    for (what, corners, under) in [("bump", bump, -100.0), ("17 edges", pieces, -50.0)] {
        let mut s = Session::default();
        walls_and_patches(&mut s, &lines_round(&corners), 2000.0, &json!({}));
        let (faces, [low, _]) = faces_and_heights(&mut s, "E");
        assert!(faces == 1 && low < under, "{what}: {faces} faces, lowest {low}");
        let told = told_past(&s).expect(what);
        assert!(!told.contains("a point"), "{told}");
    }
}

/// Form Surface with one segment each way and no continuity over face `face` of `W`, not a flat one.
fn form_over(s: &mut Session, face: usize) {
    let body = s.world_state().unwrap().body("W").unwrap().body.clone();
    assert!(face < body.face_count() && body.planar_face(face).is_none(), "face {face} is flat");
    run(s, "form.surface", json!({"body": "W", "face": face, "segments": [1, 1], "continuity": 0}));
    run(s, "form.prototype.commit", json!({"tolerance": 0.01}));
}

/// Walls 30 high over the four lines round `corners`, both ends closed by a boundary surface, which
/// between four lines is the bilinear patch on their corners, and Form Surface over the lower end
/// (face 4) or the upper one (face 5). The volume then, what was told, and the solid's heights.
fn form_over_an_end(corners: &[[f64; 3]; 4], face: usize) -> (f64, Option<String>, [f64; 2]) {
    let mut s = Session::default();
    walls_over(&mut s, &lines_round(corners), 30.0);
    for (sketch, name) in [("P", "E"), ("Q", "T")] {
        let side = |k: usize| json!({"sketch": sketch, "curves": [format!("w{k}")]});
        run(&mut s, "surface.boundary", json!({"u": [side(1), side(3)], "v": [side(2), side(4)], "body_name": name}));
    }
    run(&mut s, "surface.stitch", json!({"bodies": ["W", "E", "T"]}));
    form_over(&mut s, face);
    let (faces, heights) = faces_and_heights(&mut s, "W");
    assert_eq!(faces, 6);
    (volume(&mut s), told_past(&s), heights)
}

/// Form Surface with no guide point inside fills its loop as Patch does. Over a loop of four lines with
/// one corner nearly straight from above, 0.75.0's one sheet went to z = -22.4 and the solid of 456000
/// became one of 593555 at the lower end, 318445 at the upper. The least-bending patch on the loop's
/// own corners is the bilinear one (its second derivatives along u and v are nought, and the mixed one
/// is even), which is what closed the walls before: the volume stays plan area times height,
/// `(200 * 150 / 2 + 200 * 2 / 2) * 30` = 456000.
#[test]
fn a_form_surface_over_a_corner_nearly_straight_from_above_stays_in_its_loops_heights() {
    let corners = [[-100.0, 0.0, 0.0], [0.0, -2.0, 20.0], [100.0, 0.0, 0.0], [0.0, 150.0, 0.0]];
    for face in [4, 5] {
        let (volume, told, [low, high]) = form_over_an_end(&corners, face);
        assert!(rel(volume, 456_000.0) < 1e-6, "face {face}: {volume}");
        assert!(low > -0.02 && high < 50.02 && told.is_none(), "face {face}: {low}..{high}, {told:?}");
    }
}

/// A Form Surface that stays by its loop is the one sheet it was. Over a square with corners 10 up and
/// down in turn that sheet is as much over the middle plane as under it: `200^2 * 30` = 1200000. With
/// the corner above 80 out instead of 2 the solid has 0.75.0's volume, 694212.690 (not by hand); the
/// bilinear patch would leave it at the plan area times the height, `(15000 + 8000) * 30` = 690000.
#[test]
fn a_form_surface_that_stays_by_its_loop_keeps_its_one_sheet() {
    let saddle = [[-100.0, -100.0, -10.0], [100.0, -100.0, 10.0], [100.0, 100.0, -10.0], [-100.0, 100.0, 10.0]];
    let bow = [[-100.0, 0.0, 0.0], [0.0, -80.0, 20.0], [100.0, 0.0, 0.0], [0.0, 150.0, 0.0]];
    for (what, corners, want) in [("saddle", saddle, 1_200_000.0), ("80 out", bow, 694_212.690)] {
        let (volume, told, _) = form_over_an_end(&corners, 4);
        assert!(rel(volume, want) < 1e-6 && told.is_none(), "{what}: {volume}, {told:?}");
    }
}

/// A Form Surface that still runs out says so, as Patch does. The top of the solid falls towards one
/// side, which has a step 2 wide in it, and the far side has four notches: 22 edges, more than the
/// general fill takes, so the top becomes one sheet, 10 over a loop whose highest point is at 0.1.
#[test]
fn a_form_surface_that_still_leaves_its_loop_says_so() {
    let mut s = Session::default();
    let fall = [
        [-104.0, -28.9],
        [-100.0, -22.5],
        [-90.0, -10.0],
        [-80.0, -2.5],
        [-70.0, 0.0],
        [-60.0, 0.0],
        [-40.0, 0.0],
        [0.0, 0.0],
        [50.0, 0.0],
        [110.0, 0.0],
    ];
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Side"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": fall}));
    run(&mut s, "sketch.line", json!({"points": [[110, 0], [110, -60], [-104, -60], [-104, -28.9]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Side", "distance": 300, "direction": "symmetric", "body_name": "W", "operation": "new"}));
    let mut plan = vec![[-100.0, -100.0], [0.0, -100.0], [0.0, -102.0], [100.0, -102.0]];
    for k in 0..9 {
        let y = if k % 2 == 0 { 100.0 } else { 90.0 };
        plan.extend([[100.0 - 200.0 * f64::from(k) / 9.0, y], [100.0 - 200.0 * f64::from(k + 1) / 9.0, y]]);
    }
    assert_eq!(plan.len(), 22);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plan"}));
    run(&mut s, "sketch.line", json!({"points": plan, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Plan", "distance": 320, "direction": "symmetric", "operation": "intersect"}));
    let (faces, [_, high]) = faces_and_heights(&mut s, "W");
    assert!(faces == 24 && high < 0.2 && told_past(&s).is_none(), "{faces} faces up to {high}");
    form_over(&mut s, 0);
    let (faces, [_, high]) = faces_and_heights(&mut s, "W");
    assert!(faces == 24 && high > 5.0, "{faces} faces up to {high}");
    let told = told_past(&s).expect("a warning");
    assert!(told.contains("the surface runs"), "{told}");
}

/// `patch-steep-corner-0.75.0.sc`, saved by SolidCraft 0.75.0: walls on the loop above and the patch
/// `E`, one face down to z = -98.3. It opens as saved and says that it came out differently; Undo shows
/// this build's five patches, and so does using the rebuilt body.
#[test]
fn a_steep_patch_saved_by_0_75_0_opens_as_saved_and_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-steep-corner-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let as_saved = |s: &mut Session| {
        let (faces, [low, _]) = faces_and_heights(s, "E");
        assert!(faces == 1 && (low + 98.3).abs() < 0.1, "{faces} faces, lowest {low}");
    };
    as_saved(&mut s);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains('E') && said.contains("came out differently"), "{said}");
    as_saved(&mut s);
    run(&mut s, "edit.undo", json!({}));
    let (faces, [low, _]) = faces_and_heights(&mut s, "E");
    assert!(faces == 5 && low > -0.02, "{faces} faces, lowest {low}");
    // The body kept as saved stays through edits of the patch behind it, until the rebuilt one is
    // asked for, and the edit's reply says so: that is this build's fill of the design as it is then.
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s.settle_recheck(true);
    as_saved(&mut s);
    let told = run(&mut s, "timeline.edit", json!({"feature": "Patch1", "set": {"crown": 0.1}}))["warnings"].to_string();
    assert!(told.contains("E is kept as it was saved") && told.contains("timeline.use_rebuilt"), "{told}");
    as_saved(&mut s);
    run(&mut s, "timeline.use_rebuilt", json!({}));
    let (faces, [low, _]) = faces_and_heights(&mut s, "E");
    assert!(faces == 1 && low < -20.0 && (low + 98.3).abs() > 1.0, "crowned: {faces} faces, lowest {low}");
    run(&mut s, "timeline.edit", json!({"feature": "Patch1", "set": {"crown": 0.0}}));
    let (faces, [low, _]) = faces_and_heights(&mut s, "E");
    assert!(faces == 5 && low > -0.02, "{faces} faces, lowest {low}");
}

/// Round holes in a gently curved sheet are filled G1 and G2 (#38015): the edge has many uneven
/// knots, rounding decided the control points only the fairing holds, and the fill was refused
/// because it folded. The sheet is the cylinder through `(-50, -rise)`, `(0, 0)` and `(50, -rise)`
/// of the XZ sketch, of radius `R = (50^2 + rise^2) / (2 rise)`, so the piece cut out of it has
/// the area `∫∫ R / sqrt(R^2 - x^2)` over the hole and the fill, tangent to the sheet all round,
/// lies close to it.
#[test]
fn round_holes_in_a_curved_sheet_are_filled_tangent_to_it() {
    // (rise, the hole's centre along x, its half axes, continuity)
    let holes = [
        (3.555, -3.769, [16.581; 2], "g1"),
        (2.421, 0.0, [8.757, 3.027], "g1"),
        (2.084, 0.0, [9.323; 2], "g2"),
        (3.745, 4.601, [31.448; 2], "g1"),
        (1.886, 0.0, [17.885; 2], "g1"),
        (1.725, 0.0, [25.519, 10.991], "g1"),
        (1.935, -9.196, [14.496; 2], "g1"),
    ];
    for (rise, centre, [a, b], continuity) in holes {
        let name = format!("rise {rise}, half axes {a} and {b}, {continuity}");
        let radius = (2500.0 + rise * rise) / (2.0 * rise);
        // The sketch's plane has its y axis down Z, so the sheet rises to either side.
        let height = |x: f64| radius - (radius * radius - x * x).sqrt();
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "offset": -50, "name": "P"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-50, -rise], "through": [0, 0], "end": [50, -rise]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "P", "curves": ["a1"], "distance": 100, "body_name": "Sheet"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        if a == b {
            run(&mut s, "sketch.circle.center", json!({"center": [centre, 0], "radius": a}));
        } else {
            run(&mut s, "sketch.ellipse", json!({"center": [centre, 0], "major": [centre + a, 0], "minor_radius": b}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.trim", json!({"body": "Sheet", "curves": {"sketch": "Cut"}, "keep": [45, 45, height(45.0)]}));
        // A circle leaves one edge, an ellipse four.
        let (c, d) = (a * 0.5f64.sqrt(), b * 0.5f64.sqrt());
        let edges: Vec<[f64; 3]> = if a == b {
            vec![[centre - a, 0.0, height(centre - a)]]
        } else {
            [[c, d], [c, -d], [-c, d], [-c, -d]].map(|[x, y]| [centre + x, y, height(centre + x)]).to_vec()
        };
        run(&mut s, "surface.patch", json!({"body": "Sheet", "edges": edges, "continuity": continuity, "body_name": "Fill"}));
        let body = s.world_state().unwrap().body("Fill").unwrap().body.clone();
        // x = centre + a sin t makes the integrand smooth, so the midpoint rule is exact to rounding.
        let steps = 2000;
        let area: f64 = (0..steps)
            .map(|i| {
                let t = std::f64::consts::PI * ((f64::from(i) + 0.5) / f64::from(steps) - 0.5);
                let x = centre + a * t.det_sin();
                2.0 * a * b * t.det_cos().det_powi(2) * radius / (radius * radius - x * x).sqrt()
            })
            .sum::<f64>()
            * std::f64::consts::PI
            / f64::from(steps);
        let got = solidcraft_kernel::measure(&body).unwrap().area;
        assert!((got - area).abs() < 1e-3 * area, "{name}: area {got} against {area}");
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
        let off = mesh.positions.iter().map(|p| (p.x.det_hypot(p.z - radius) - radius).abs()).fold(0.0, f64::max);
        assert!(off < 0.2, "{name}: {off} mm from the sheet");
        // The fill faces along the sheet's normal at every point of the mesh: a small steep spot
        // would not show in the distance. Its normals lean at most 0.45 degrees, 0.70.0's 9.7.
        assert_eq!(mesh.normals.len(), mesh.positions.len());
        let lean = mesh.positions.iter().zip(&mesh.normals).map(|(p, n)| {
            let out = Vec3::new(p.x, 0.0, p.z - radius).normalized().unwrap();
            n.normalized().unwrap().dot(out).abs()
        });
        let least = lean.fold(1.0, f64::min);
        assert!(least > 0.5f64.to_radians().det_cos(), "{name}: the fill leans, cosine {least}");
    }
}

/// `patch-round-hole-0.70.0.sc`, saved by SolidCraft 0.70.0: the last hole above, its sheet `d` =
/// 100 mm long. 0.70.0's fill is another surface than this build's, so the design opens as saved
/// and says so; Undo shows this build's, and so does an edit of `d`, which the hole doesn't
/// depend on. The area is the calculated one, 660.264463 mm^2: a cylinder's piece over a circle.
#[test]
fn a_round_hole_filled_by_0_70_0_opens_as_saved_and_says_it_came_out_differently() {
    let area = |s: &mut Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Fill").unwrap().body).unwrap().area;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-round-hole-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = area(&mut s);
    assert!((saved - 660.272716).abs() < 1e-5, "0.70.0's own fill: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Fill") && said.contains("came out differently"), "{said}");
    assert!((area(&mut s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = area(&mut s);
    assert!((rebuilt - 660.264463).abs() < 0.005, "rebuilt: {rebuilt}");
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "102 mm"}));
    let longer = area(&mut s);
    assert!((longer - 660.264463).abs() < 0.005, "on a longer sheet: {longer}");
}

/// #41578: a round opening of radius 10 whose rim is two half-ellipses lying in two slightly
/// tilted planes meeting at (±10, 0, 20) and rising at y = ±10 must fill near its rim (area
/// between π·10² and the two flat half-ellipses' area, height near the rim's rise) instead of
/// blowing up into a tall dome (214 mm high for a 0.1 mm rise). One half rising 3 mm and the
/// other falling 3 mm lies in a single plane and keeps its single planar face (327.99 mm²);
/// `continuity: "g1"` on the 0.1 mm crease builds a smooth tangent dome cap on the cylinder.
#[test]
fn a_two_curve_round_opening_with_nearly_flat_tilted_halves_fills_near_its_rim() {
    let build_tube = |r1: f64, r2: f64| -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "CP1"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "through": [0, 10], "end": [-10, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "CP1", "curves": ["a1"], "distance": 40, "body_name": "P1"}));
        run(&mut s, "surface.trim", json!({"body": "P1", "plane": {"origin": [0, 0, 20], "normal": [0.0, -r1 / 10.0, 1.0]}, "keep": [0, 10, 1]}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "CP2"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "through": [0, -10], "end": [-10, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "CP2", "curves": ["a1"], "distance": 40, "body_name": "P2"}));
        run(&mut s, "surface.trim", json!({"body": "P2", "plane": {"origin": [0, 0, 20], "normal": [0.0, r2 / 10.0, 1.0]}, "keep": [0, -10, 1]}));
        run(&mut s, "surface.stitch", json!({"bodies": ["P1", "P2"], "allow_open": true}));
        s
    };

    let circle_area = std::f64::consts::PI * 100.0;
    for (r1, r2) in [(0.1_f64, 0.1_f64), (1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (6.0, 6.0)] {
        let mut s = build_tube(r1, r2);
        run(&mut s, "surface.patch", json!({"body": "P1", "edges": [[0.0, 10.0, 20.0 + r1], [0.0, -10.0, 20.0 + r2]], "body_name": "P"}));
        let body = s.world_state().unwrap().body("P").unwrap().body.clone();
        assert_eq!(body.face_count(), 5, "{r1}/{r2}: ring of 5 faces");
        let got = solidcraft_kernel::measure(&body).unwrap();
        let bounds = body.exact_bounds().unwrap();
        let max_area = 0.5 * circle_area * ((1.0 + (r1 / 10.0).det_powi(2)).sqrt() + (1.0 + (r2 / 10.0).det_powi(2)).sqrt());
        let rise_max = r1.max(r2);
        let z_min = bounds.min.z;
        let z_max = bounds.max.z;
        assert!(got.area >= circle_area - 1e-2 && got.area <= max_area + 1e-2, "{r1}/{r2}: area {} outside [{circle_area}, {max_area}]", got.area);
        assert!(z_min >= 20.0 - 1e-2 && z_max <= 20.0 + rise_max + 2e-2, "{r1}/{r2}: z=[{z_min}, {z_max}]");
    }

    // One half rising 3 mm and the other falling 3 mm lies in a single tilted plane: 1 face,
    // exact ellipse area π·10·√(10² + 3²) ≈ 327.99 mm².
    let mut s = build_tube(3.0, -3.0);
    run(&mut s, "surface.patch", json!({"body": "P1", "edges": [[0.0, 10.0, 23.0], [0.0, -10.0, 17.0]], "body_name": "P"}));
    let flat = s.world_state().unwrap().body("P").unwrap().body.clone();
    assert_eq!(flat.face_count(), 1, "+3/-3: single planar face");
    let flat_area = solidcraft_kernel::measure(&flat).unwrap().area;
    let exact_ellipse = circle_area * (1.0 + 0.09_f64).sqrt();
    assert!((flat_area - exact_ellipse).abs() < 1e-2, "+3/-3: area {flat_area} against {exact_ellipse}");

    // With G1 continuity, a rim 0.001 mm off level matches the level rim's tangent cap height
    // (~4.77 mm) without jumping, and the 0.1 mm crease (refused on main) builds a smooth tangent
    // dome cap (~5.6 mm high).
    let g1_height = |rise: f64| -> (f64, f64) {
        let mut s = build_tube(rise, rise);
        run(
            &mut s,
            "surface.patch",
            json!({"body": "P1", "edges": [[0.0, 10.0, 20.0 + rise], [0.0, -10.0, 20.0 + rise]], "continuity": "g1", "body_name": "P"}),
        );
        let body = s.world_state().unwrap().body("P").unwrap().body.clone();
        assert_eq!(body.face_count(), 5, "g1 {rise}: ring of 5 faces");
        let area = solidcraft_kernel::measure(&body).unwrap().area;
        let bounds = body.exact_bounds().unwrap();
        assert!(bounds.min.z >= 20.0 - 1e-2, "g1 {rise}: z_min={}", bounds.min.z);
        (bounds.max.z - 20.0, area)
    };
    let (h_level, _) = g1_height(0.0);
    let (h_tiny, _) = g1_height(0.001);
    assert!((h_tiny - h_level).abs() < 0.05, "g1 0.001 mm off level jumped: {h_tiny} vs level {h_level}");
    let (h_01, g1_area) = g1_height(0.1);
    assert!(g1_area > circle_area && g1_area < 2.0 * circle_area + 50.0, "g1 0.1/0.1 area {g1_area}");
    assert!(h_01 > h_level - 0.5 && h_01 < h_level + 1.5, "g1 0.1/0.1 height {h_01} vs level {h_level}");
}
