//! Steps on thickened lofts that 0.69.0 builds: a round on a rim, and Offset Surface on one face
//! of a loft that was split along its sides, in designs saved by 0.69.0 (#36577). A thicken that
//! 0.69.0 refused, in a design it saved (#38064). And a thicken of stitched sheets that 0.70.0
//! built short of a wall (#37023), 0.72.0 with a wall inside out (#39232), or 0.74.0 short of a
//! floor (#41938).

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

/// Sheets 41.3, 23.6, 34.9 and 17.2 long and 50 tall on one edge at right angles, stitched and
/// thickened by -1 to one side. Stitch sews them in two pairs, and 0.70.0 saved a body with most
/// of the walls left out, 640 mm³. Each pair's walls are inside its angle, the two lengths less
/// the corner square, and only touch along the edge: (41.3 + 23.6 - 1 + 34.9 + 17.2 - 1) · 50 =
/// 5750. Opened, the body is shown as saved, the rebuild says it came out differently and keeps
/// it, and Undo shows every wall.
#[test]
fn a_thicken_of_four_sheets_saved_by_0_70_0_opens_as_saved_and_undo_shows_every_wall() {
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let mut opened = open("thicken-four-sheets-0.70.0.sc");
    let saved = volume(&mut opened);
    assert!(rel(saved, 640.0) < 1e-9, "{saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    let kept = volume(&mut opened);
    assert!(rel(kept, 640.0) < 1e-9, "{kept}");
    run(&mut opened, "edit.undo", json!({}));
    let now = volume(&mut opened);
    assert!(rel(now, 5750.0) < 1e-9, "{now}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// Two flat sheets, 10 x 10 and 15 x 10, that face different ways across a seam left open by
/// 0.0001 mm, thickened by 1. 0.72.0 saved `150 - 100 = 50` mm³ for the 250 the two walls hold.
/// Opened, the body is shown as saved, the rebuild says it came out differently and keeps it, and
/// Undo shows both walls.
#[test]
fn a_thicken_across_an_open_seam_saved_by_0_72_0_opens_as_saved_and_undo_shows_both_walls() {
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let mut opened = open("thicken-across-an-open-seam-0.72.0.sc");
    let saved = volume(&mut opened);
    assert!(rel(saved, 50.0) < 1e-6, "{saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    let kept = volume(&mut opened);
    assert!(rel(kept, 50.0) < 1e-6, "{kept}");
    run(&mut opened, "edit.undo", json!({}));
    let now = volume(&mut opened);
    assert!(rel(now, 250.0) < 1e-6, "{now}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// Two 50 × 50 floors beside each other, a 20 high wall up from each long free edge of the second,
/// stitched and thickened by 2 half each way (#41938). 0.74.0 saved the second floor and its walls,
/// (50 + 2 · 20) · 50 · 2 = 9000, and left the first floor's 5000 out. Opened, the body is shown as
/// saved, the rebuild says it came out differently and keeps it, and Undo shows both floors,
/// 14000. The same floor with its walls, without the other one, is whole in 0.74.0: it opens and
/// rebuilds with nothing said.
#[test]
fn a_thicken_saved_by_0_74_0_without_one_floor_says_so_and_a_whole_one_rebuilds() {
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    for (file, whole) in [("thicken-floor-left-out-0.74.0.sc", false), ("thicken-floor-two-walls-0.74.0.sc", true)] {
        let mut opened = open(file);
        assert!(rel(volume(&mut opened), 9000.0) < 1e-9, "{file}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(rel(volume(&mut opened), 9000.0) < 1e-9, "{file}, kept as saved");
        if whole {
            assert!(said.is_empty(), "{said}");
        } else {
            assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
            run(&mut opened, "edit.undo", json!({}));
            let now = volume(&mut opened);
            assert!(rel(now, 14000.0) < 1e-9, "{now}");
        }
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    }
}

/// A loft from a circle of radius 1 to a triangle 1.5 above it, and a spline 1 long extruded by 1,
/// thickened half each way (#41938): the whole walls, the sheet's area times the thickness, are
/// built. The kernel reads a patch in each of them as outside, which is no reason to say that part
/// of the sheet is missing.
#[test]
fn thin_walls_on_a_loft_and_on_a_spline_sheet_are_whole() {
    let half = 0.75f64.sqrt() * 0.8;
    let plane = |z: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    let loft = |s: &mut Session| {
        run(s, "sketch.create", json!({"name": "S0", "plane": plane(0.0)}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1, "connect": false}));
        run(s, "sketch.finish", json!({}));
        run(s, "sketch.create", json!({"name": "S15", "plane": plane(1.5)}));
        let corners = [[1.0, 0.0], [-0.5, half], [-0.5, -half]];
        run(s, "sketch.line", json!({"points": corners, "closed": true, "infer": false}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S15"}], "body_name": "B"}));
    };
    let spline = |s: &mut Session| {
        run(s, "sketch.create", json!({"name": "S0", "plane": plane(0.0)}));
        let points = [
            [0.0, 0.1470731854263862],
            [0.2, -0.03928180553217192],
            [0.4, 0.03280464770770525],
            [0.6, -0.16312995376550263],
            [0.8, -0.14944081172816676],
            [1.0, -0.17131879186818288],
        ];
        run(s, "sketch.spline.fit_point", json!({"points": points}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.extrude", json!({"sketch": "S0", "curves": ["s1"], "distance": 1, "body_name": "B"}));
    };
    let whole = |sheet: &dyn Fn(&mut Session), thickness: f64, within: f64| {
        let mut s = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
        sheet(&mut s);
        let area = run(&mut s, "inspect.measure", json!({}))["total"]["area_mm2"].as_f64().unwrap();
        let wall = json!({"bodies": ["B"], "thickness": thickness, "symmetric": true, "operation": "new", "body_name": "R"});
        run(&mut s, "surface.thicken", wall);
        let volume = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(volume, area * thickness) < within, "{thickness}: {volume}, not {}", area * thickness);
    };
    as_the_app(|| {
        for thickness in [0.018, 0.019, 0.02, 0.021, 0.022] {
            whole(&loft, thickness, 1e-4);
        }
        // (each skin is fitted to within 1e-6, which is 0.5 % of a wall of 0.0004)
        for thickness in [0.0002, 0.0004] {
            whole(&spline, thickness, 5e-3);
        }
    });
}

/// The tube of [`split_thickened_tube`] split at z = 10, and with a 0.4 mm chamfer round one end's
/// rim, in mm³ (0.70.0's and 0.69.0's).
const TUBE: f64 = 61894.26972972355;
const TUBE_CHAMFERED: f64 = 61881.07479852559;

/// Runs `f` as the application does with "Certify geometry" off, a new design's setting; tests
/// certify otherwise, and certified these blends are refused.
fn as_the_app(f: impl FnOnce()) {
    solidcraft_kernel::rigor::following_designs(f);
}

/// A tube lofted through three closed splines, `tall` times as high as drawn here, split along its
/// sides by z = `height` and thickened by `thickness`.
fn split_thickened_tube(tall: f64, height: f64, thickness: f64) -> Session {
    let mut s = Session::default();
    for (y, points) in [
        (-50, [[-30.0, 0.0], [0.0, -20.0], [30.0, 0.0], [0.0, 20.0]]),
        (0, [[-36.0, 2.0], [0.0, -26.0], [38.0, 0.0], [2.0, 24.0]]),
        (50, [[-25.0, 0.0], [0.0, -22.0], [28.0, 4.0], [0.0, 18.0]]),
    ] {
        let points = points.map(|[x, z]| [x, tall * z]);
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, y, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": points, "periodic": true}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}]}));
    let plane = json!({"origin": [0, 0, height], "normal": [0, 0, 1]});
    run(&mut s, "solid.split_face", json!({"body": "Body1", "faces": ["F4:face:0"], "plane": plane}));
    run(&mut s, "surface.thicken", json!({"bodies": ["Body1"], "thickness": thickness, "symmetric": false}));
    s
}

/// Chamfers and a round of 0.4 mm on the end rims of a split, thickened tube, each picked at one
/// edge and run round the rim across the seams between the split faces. The volumes are 0.69.0's.
/// Where two of the blends meet at a seam, the corner they share lies 8.3e-5 mm off one of them,
/// a little more than the tolerance they are first built to: they build at the second, looser one.
#[test]
fn the_rims_of_a_split_thickened_loft_take_a_chamfer_and_a_round() {
    as_the_app(|| {
        for (tall, height, command, size, pick, want) in [
            (1.4, 10.0, "solid.fillet", "radius", [-32.34014469330711, -50.90357015115314, 5.82478882292982], 71194.9328748061),
            (1.4, 12.0, "solid.fillet", "radius", [-0.0032110967011914782, -50.774590612943925, 31.104836260714187], 71194.93208854926),
            (1.0, 12.0, "solid.chamfer", "distance", [-30.628451796328797, -50.86517537950814, 8.070931709862721], 61880.187218363244),
            (1.0, 15.0, "solid.chamfer", "distance", [0.0011786991940496764, -50.56035857016774, 23.150555213645085], 61880.19101167747),
        ] {
            let mut s = split_thickened_tube(tall, height, 3.2);
            run(&mut s, command, json!({"edges": [pick], size: 0.4, "body": "Body2"}));
            last_body(&mut s, "Body2", "volume_mm3", want, 13);
        }
    });
}

/// `thicken-walls-leaning-differently-refused-0.69.0.sc`, saved by 0.69.0: a block of 35 x 35 x 10
/// from (-5, -5, 5), cut by two flat walls, lofted from z = 0 to 20 and thickened 1 outwards. The
/// first is x = 20, the second y = 20, each to the other. The parameter `lean` then took the first
/// wall's top from x = 20 to 22, and 0.69.0 refused the thicken and saved the block uncut (#38064).
///
/// At height z the leaning wall is at x = 20 + z / 10 and its offset L = sqrt(1.01) further out, the
/// upright one's 1. The section of the thickened walls is 20 L + (20 + z / 10) + L, on average 21 L +
/// 21 over z = 5 to 15, so 210 L + 210 is cut out of 12250. The design opens as saved, then shows it
/// cut, the note naming the step that builds now, and Undo shows it as saved.
#[test]
fn a_thicken_of_walls_that_lean_differently_refused_by_0_69_0_builds_when_opened() {
    let block = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap().volume;
    let (whole, cut) = (12250.0, 12250.0 - 210.0 * (1.01_f64.sqrt() + 1.0));
    let mut s = open("thicken-walls-leaning-differently-refused-0.69.0.sc");
    assert!(rel(block(&s), whole) < 1e-9, "shown as saved: {}", block(&s));
    assert!(s.model.results.iter().any(|r| r.error.is_some()), "0.69.0 refused the thicken");
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Block");
    assert!(rel(block(&s), whole) < 1e-9, "kept as saved: {}", block(&s));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(block(&s), cut) < 1e-9, "rebuilt: {} against {cut}", block(&s));
}

/// Offset Surface on a face of a tube split along its sides and thickened 2 mm inwards, where
/// 0.69.0 refused it: the seam is fitted tightly enough for the offset's proof. The areas are
/// 0.70.0's, which also saved the design: opened, its offset still builds at another distance.
#[test]
fn an_offset_of_a_split_thickened_lofts_face_builds_as_in_0_70_0() {
    as_the_app(|| {
        let area = 6460.727;
        let mut s = split_thickened_tube(1.2, 13.0, -2.0);
        let face = json!([10.930892334451565, 47.7666405510921, 18.73657032031797]);
        run(&mut s, "surface.offset", json!({"faces": [face], "distance": -0.6, "body": "Body2"}));
        last_body(&mut s, "Body3", "area_mm2", area, 1);
        let mut s = open("split-thickened-loft-offset-surface-0.70.0.sc");
        last_body(&mut s, "Body3", "area_mm2", area, 1);
        run(&mut s, "parameters.change", json!({"name": "lift", "expression": "-0.5 mm"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        last_body(&mut s, "Body3", "area_mm2", area - 21.333605, 1);
    });
}

/// The tube split at z = 10 with a chamfer on its rim, saved by 0.69.0: it rebuilds as saved, and
/// builds again at 0.3 mm, where the chamfer takes 9/16 of what it takes at 0.4 mm. Turning
/// "Certify geometry" on and off again builds every feature anew on this thread; the rebuild after
/// an open runs on one of its own, which certifies in tests.
#[test]
fn a_chamfer_on_a_split_thickened_lofts_rim_saved_by_0_69_0_rebuilds() {
    as_the_app(|| {
        let mut s = open("split-thickened-loft-rim-chamfer-0.69.0.sc");
        last_body(&mut s, "Body2", "volume_mm3", TUBE_CHAMFERED, 13);
        for on in [true, false] {
            run(&mut s, "document.certify_geometry", json!({"on": on}));
            assert_eq!(s.doc.certify_geometry, on);
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        last_body(&mut s, "Body2", "volume_mm3", TUBE_CHAMFERED, 13);
        run(&mut s, "parameters.change", json!({"name": "rim", "expression": "0.3 mm"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let m = run(&mut s, "inspect.measure", json!({}));
        let taken = TUBE - m["bodies"].as_array().unwrap().last().unwrap()["volume_mm3"].as_f64().unwrap();
        let want = (TUBE - TUBE_CHAMFERED) * 9.0 / 16.0;
        assert!(rel(taken, want) < 0.01, "{taken} against {want}");
    });
}

/// The same tube without the chamfer, saved by 0.70.0, which refuses the chamfer: it opens as
/// saved with nothing said, and then takes the chamfer.
#[test]
fn a_split_thickened_loft_saved_by_0_70_0_opens_as_saved_and_takes_the_chamfer() {
    as_the_app(|| {
        let mut s = open("split-thickened-loft-0.70.0.sc");
        last_body(&mut s, "Body2", "volume_mm3", TUBE, 10);
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
        last_body(&mut s, "Body2", "volume_mm3", TUBE, 10);
        let pick = [8.041310700812351, 50.65618425650359, -23.95884133469695];
        run(&mut s, "solid.chamfer", json!({"edges": [pick], "distance": 0.4, "body": "Body2"}));
        last_body(&mut s, "Body2", "volume_mm3", TUBE_CHAMFERED, 13);
    });
}

/// `loft-face-reversed-then-thickened-0.70.0.sc`: the loft between two waves (61 and 25 points) of
/// #36364, which 0.70.0 built with one of its three faces facing the other way, that face turned
/// with Reverse Normal as its message suggested, and the sheet thickened by 1 mm. A loft's faces
/// all face one way now, so the step turns one away from the others and Thicken1 can't be rebuilt.
/// The design opens with the body as 0.70.0 saved it, and says so. Without the Reverse Normal step
/// nothing fails any more, and the rebuilt body, once asked for, is what a new design gives (the
/// loft's faces face the other side than in 0.70.0, so the volume differs).
#[test]
fn a_loft_face_turned_by_hand_and_thickened_in_0_70_0_opens_as_saved_and_builds_without_that_step() {
    let mut s = open("loft-face-reversed-then-thickened-0.70.0.sc");
    let slab = |s: &mut Session, want: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let slabs: Vec<f64> =
            m["bodies"].as_array().unwrap().iter().filter(|b| b["name"] == "Slab").map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
        assert!(matches!(slabs.as_slice(), [v] if rel(*v, want) < 2e-6), "{when}: {slabs:?}, not {want}: {:?}", s.model.results);
    };
    slab(&mut s, 2421.87292099807, "shown as it was saved at first");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Thicken1 can't be rebuilt in this version (") && said.contains("face different ways"), "{said}");
    slab(&mut s, 2421.87292099807, "kept as saved");
    run(&mut s, "timeline.delete", json!({"feature": "ReverseNormal1"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    slab(&mut s, 2421.87292099807, "still kept as saved");
    run(&mut s, "timeline.use_rebuilt", json!({"bodies": ["Slab"]}));
    slab(&mut s, 2410.565, "built again");
}

/// A thickened loft split down the middle and one half cut by the other's mirror image, saved by
/// 0.70.0 (#36677). The halves only touch, so the cut leaves its target as it was: the 11 faces the
/// split gave it. 0.70.0 also left slivers beside the edge the halves share: 15 faces in the kernel,
/// which Measure counts as 12 (0.70.0 itself counted 13). Opened, the half is shown as saved; its
/// rebuild has the same shape without the slivers, so that is shown and nothing is said (#37506),
/// with the volume it had: the edges fitted on its walls differ by the build that fitted them (see
/// `last_body`), which moves 13142 mm³ by 0.00005 mm³, 4e-9 of it.
#[test]
fn a_half_cut_by_its_mirror_image_in_0_70_0_opens_without_its_slivers() {
    let half = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Body2"]}));
        let b = &m["bodies"][0];
        assert_eq!(b["name"], "Body2", "{m}");
        (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
    };
    let mut s = open("mirrored-halves-cut-0.70.0.sc");
    let (saved, faces) = half(&mut s);
    // the split's 11, and up to the 4 slivers the kernel may count
    assert!((11..=15).contains(&faces), "shown as saved: {faces}");
    assert!(s.rechecking(), "the saved half is compared with a rebuild");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    let (volume, faces) = half(&mut s);
    assert!(rel(volume, saved) < 1e-7 && faces == 11, "rebuilt: {volume} with {faces} faces, against {saved}");
}

/// Two walls with sloping tops, stitched at a corner of 0.2 degrees and thickened by 0.72 half each way
/// (#43257), the sheet's area by the thickness. 0.76.0 couldn't rebuild what 0.75.0 saved. Opened, it is
/// rebuilt to the same body with nothing said.
#[test]
fn a_symmetric_thicken_at_a_gentle_corner_saved_by_0_75_0_rebuilds() {
    let mut s = open("thicken-gentle-corner-symmetric-0.75.0.sc");
    last_body(&mut s, "T", "volume_mm3", 1730.6882093049423, 9);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    last_body(&mut s, "T", "volume_mm3", 1730.6882093049423, 9);
}
