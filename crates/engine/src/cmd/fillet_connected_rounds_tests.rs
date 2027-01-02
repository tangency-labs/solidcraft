use std::cell::Cell;

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use super::*;
use crate::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn bottom_rounds() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name":"corner_radius", "expression":"2 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Rectangle"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[25,25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"edges":[[12.5,0,0],[25,12.5,0],[12.5,25,0],[0,12.5,0]], "radius":"2 mm"}));
    s
}

fn volume(s: &mut Session) -> f64 {
    let value = run(s, "inspect.measure", json!({}));
    assert_eq!(value["body_count"], 1);
    let state = s.model.state();
    let body = &state.body("Block").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    value["total"]["volume_mm3"].as_f64().unwrap()
}

/// #36397. Only the edge common to both faces may be passed to the blend.
#[test]
fn between_faces_rounds_only_the_shared_edge_of_a_cube() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":30,"width":30,"height":30,"body_name":"Block"}));
    let reply = run(&mut s, "solid.fillet", json!({"between_faces":[[15,15,30],[15,0,15]],"radius":3}));
    let picks = reply["picks"].as_array().unwrap();
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0]["edge"], "F1:+z|F1:-y");
    assert_eq!(picks[0]["pick"], json!([15., 0., 30.]));
}

#[test]
fn between_faces_saves_only_the_common_edge() {
    for faces in [json!([[20, 15, 10], [20, 0, 5]]), json!(["F1:-y", "F1:+z"])] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"}));
        run(&mut s, "solid.fillet", json!({"between_faces":faces,"radius":2}));
        let f = s.doc.features.last().unwrap();
        let FeatureKind::Fillet { faces, edges, tangent_chain, .. } = &f.kind else { panic!() };
        assert!(faces.is_empty() && !tangent_chain);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].0, Vec3::new(20., 0., 10.));
        assert_eq!(f.edge_names.len(), 1);
        assert!(!f.edge_names[0].is_empty());
        let bytes = crate::io::write_design_container(&s.doc).unwrap();
        let reopened = Session::new(crate::io::read_design(&bytes).unwrap());
        let saved = reopened.doc.features.last().unwrap();
        assert_eq!(saved.edge_names, f.edge_names);
        let FeatureKind::Fillet { faces, edges, tangent_chain, .. } = &saved.kind else { panic!() };
        assert!(faces.is_empty() && !tangent_chain);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].0, Vec3::new(20., 0., 10.));
    }
}

/// #36419. At each section one square less a quarter disc is removed
/// from the original box. The bevel has gone, so its area is not subtracted.
#[test]
fn between_faces_replaces_only_a_named_straight_chamfer() {
    fn check(s: &mut Session, radius: f64) {
        let expected = 40. * 30. * 10. - 40. * radius * radius * (1. - std::f64::consts::PI / 4.);
        assert!((volume(s) - expected).abs() < 1e-6);
        let state = s.model.state();
        let body = state.body("Block").unwrap();
        assert_eq!(body.body.face_count(), 7);
        let names = solidcraft_doc::naming::face_names(body);
        let id = s.doc.features.last().unwrap().id;
        let round = format!("F{id}:blend(F1:+z|F1:-y)");
        for name in ["F1:+z", "F1:-y", &round] {
            let face = names.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name} missing from {names:?}"));
            assert!(solidcraft_doc::naming::face_name_exact(body, face));
        }
    }

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"}));
    run(&mut s, "solid.chamfer", json!({"edges":[[20,0,10]],"distance":1,"name":"Bevel"}));
    run(&mut s, "solid.fillet", json!({"between_faces":[[20,15,10],[20,0,5]],"radius":2,"name":"Round"}));
    let f = s.doc.features.last().unwrap();
    let FeatureKind::Fillet { style, edges, faces, .. } = &f.kind else { panic!() };
    assert_eq!(*style, solidcraft_doc::FilletStyle::AcrossChamfer);
    assert!(edges.is_empty() && faces.len() == 3);
    assert_eq!(f.face_names, ["F1:+z", "F1:-y", "F2:blend(F1:+z|F1:-y)"]);
    check(&mut s, 2.);
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - (12000. - 40. * 0.5)).abs() < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    check(&mut s, 2.);
    run(&mut s, "timeline.edit", json!({"feature":"Bevel","set":{"distance":"1.5 mm"}}));
    check(&mut s, 2.);
    run(&mut s, "timeline.edit", json!({"feature":"Round","set":{"radius":"3 mm"}}));
    check(&mut s, 3.);
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut reopened = Session::new(crate::io::read_design(&bytes).unwrap());
    check(&mut reopened, 3.);
}

/// The two end faces also touch the strip on opposite edges, but they
/// did not make the chamfer. A radius of 10 mm would consume the front face.
#[test]
fn between_faces_rejects_wrong_supports_and_overflow_without_losing_the_bevel() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"}));
    run(&mut s, "solid.chamfer", json!({"edges":[[20,0,10]],"distance":1}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    for args in [
        json!({"between_faces":["F1:-x","F1:+x"],"radius":2}),
        json!({"between_faces":["F1:+z","F1:-y"],"radius":2,"type":"chord"}),
        json!({"between_faces":["F1:+z","F1:-y"],"radius":2,"fit":"reduce"}),
        json!({"between_faces":["F1:+z","F1:-y"],"radius":0}),
        json!({"between_faces":["F1:+z","F1:-y"],"radius":10}),
        json!({"between_faces":["F1:+z","F1:-y"],"radius":10.1,"overflow":"roll_past"}),
        json!({"between_faces":["F1:+z","F1:-y"],"radius":1000}),
    ] {
        assert!(s.execute("solid.fillet", &args).is_err(), "{args}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
    let picks = json!({"between_faces":["F1:-y","F1:+z"],"radius":2});
    run(&mut s, "solid.fillet", picks.clone());
    // The new round is a named blend too, but is no longer a chamfer.
    let rounded = s.doc.to_json();
    assert!(s.execute("solid.fillet", &picks).is_err());
    assert_eq!(s.doc.to_json(), rounded);
}

#[test]
fn between_faces_refuses_invalid_pairs_without_changing_the_design() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"}));
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"corner":[50,0,0],"body_name":"Other","operation":"new"}));
    let before = s.doc.to_json();
    for (args, reason) in [
        (json!({"between_faces":[[20,15,10],[20,15,0]]}), "share an edge"),
        (json!({"between_faces":[[20,15,10],[10,15,10]]}), "different faces"),
        (json!({"between_faces":[[20,15,10],[60,15,10]]}), "one solid"),
        (json!({"between_faces":[[20,15,10]]}), "two faces"),
        (json!({"between_faces":[[20,15,10],[20,0,5]],"faces":[[20,15,10]]}), "without"),
        (json!({"between_faces":true,"faces":[[20,15,10],[20,0,5]]}), "two faces"),
        (json!({"between_faces":[[20,15,10],[20,0,5]],"edges":[[40,0,5]]}), "edges"),
        (json!({"between_faces":[[20,15,10],[20,0,5]],"tangent_chain":true}), "tangent_chain"),
        (json!({"between_faces":[[20,15,10],[20,0,10]]}), "inside one face"),
    ] {
        let mut p = args;
        p["radius"] = json!(2);
        let err = s.execute("solid.fillet", &p).unwrap_err().to_string();
        assert!(err.contains(reason), "{p}: {err}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// #38226: a block cut by four slanted planes through one point, and two neighbouring edges rounded
/// there. The two edges are pieces of one curve that bends at the point. Rounding put the end of a
/// piece on one side of the bend or the other, by the size of the sketches the planes were cut
/// with, and at every third size the fillet was refused. The sketches only have to reach past the
/// block, so their size may change nothing.
///
/// The block inside the four planes has 4991.786206 mm³, and the rounds of 0.298 mm take 0.078407
/// off: the integral is worked out at `uneven_corner` in solidcore's blend tests.
#[test]
fn two_rounds_at_an_uneven_four_plane_corner_build_at_every_size_of_its_sketches() {
    let planes = [
        ([-0.937_243_386_695_957_5, -0.348_675_829_524_634_4, 0.0], [0.030_623_081_735_515_05, -0.082_315_085_837_727_86, 0.996_135_760_581_130_6]),
        ([-0.675_117_652_329_947_9, 0.737_710_075_512_392_3, 0.0], [-0.194_740_781_356_677_97, -0.178_217_627_068_605_2, 0.964_528_125_810_038_8]),
        ([-0.699_047_282_091_671_6, 0.715_075_448_746_666_8, 0.0], [0.183_241_366_417_257_02, 0.179_134_075_131_879_15, 0.966_609_323_749_871]),
        ([-0.546_843_821_307_226_4, -0.837_234_635_629_767_9, 0.0], [-0.094_254_674_567_275_17, 0.061_562_893_152_010_45, 0.993_642_826_426_564_2]),
    ];
    for half in [40.0, 48.5, 50.2, 60.0, 67.2, 79.1] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-10, -20, -10], "length": 20, "width": 24, "height": 20, "operation": "new", "body_name": "A"}));
        for (i, (x, y)) in planes.iter().enumerate() {
            let name = format!("P{i}");
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": x, "y_dir": y}, "name": name}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-half, -half], "p1": [half, half]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": name, "distance": 80, "operation": "cut", "targets": ["A"]}));
        }
        let edges = json!([[-1.299_636_905_085_343_8, -0.953_849_855_369_586_4, 5.0], [-1.062_725_476_158_241_6, -0.865_713_422_317_516_1, 5.0]]);
        run(&mut s, "solid.fillet", json!({"body": "A", "edges": edges, "radius": 0.298}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{half}: {:?}", s.model.results);
        let got = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - 4_991.707_800).abs() < 1e-3, "{half}: {got}");
    }
}

/// Refs #9582: replay the reported two vertical edges, rather than a different round.
#[test]
fn reported_two_edge_round_on_a_74_by_50_by_45_block() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[74,50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":45,"body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"edges":[[74,0,22.5],[0,0,22.5]],"radius":5}));
    // Each vertical round removes a 5² square less a quarter-disc, over 45 mm.
    let expected = 74.0 * 50.0 * 45.0 - 2.0 * 25.0 * (1.0 - std::f64::consts::PI / 4.0) * 45.0;
    assert!((volume(&mut s) - expected).abs() < 1e-6);
}

#[test]
fn issue1557_fillet_recomputes_and_survives_undo_and_reload() {
    for edges in [json!([[25, 0, 6]]), json!([[25, 0, 6], [24.287266336668306, 0.7127336633316916, 0.48266373325510686]])] {
        let mut s = bottom_rounds();
        let before = volume(&mut s);
        let out = run(&mut s, "solid.fillet", json!({"edges":edges, "radius":"corner_radius"}));
        let id = out["feature"].as_u64().unwrap();
        let after = volume(&mut s);
        assert!(after < before - 1.0);
        assert_eq!(s.doc.features.len(), 4);
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - before).abs() < 1e-6);
        run(&mut s, "edit.redo", json!({}));
        assert!((volume(&mut s) - after).abs() < 1e-6);
        run(&mut s, "parameters.change", json!({"name":"corner_radius", "expression":"1 mm"}));
        let smaller = volume(&mut s);
        assert!(smaller > after && smaller < before);
        assert!(run(&mut s, "timeline.inspect", json!({"feature":id}))["error"].is_null());
        let bytes = crate::io::write_design_container(&s.doc).unwrap();
        let mut reopened = Session::new(crate::io::read_design(&bytes).unwrap());
        assert!((volume(&mut reopened) - smaller).abs() < 1e-6);
        assert_eq!(reopened.doc.features.len(), 4);
    }
}

#[test]
fn issue1557_failed_radius_keeps_the_existing_rounds() {
    let mut s = bottom_rounds();
    let before = s.doc.to_json();
    let v = volume(&mut s);
    let undo = s.undo.len();
    assert!(s.execute("solid.fillet", &json!({"edges":[[25,0,6]], "radius":"1000 mm"})).is_err());
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
    assert!((volume(&mut s) - v).abs() < 1e-6);
}

/// Volume of the one body, which must be valid.
fn valid_volume(s: &mut Session, body: &str) -> f64 {
    let state = s.model.state();
    let b = &state.body(body).unwrap().body;
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// #40430. The two rim rounds leave a 4.5 mm upright between their mitres. The
/// parallel sections in solidcore-ops' `upright_between_rims` give the same volume
/// and area on either outline, with and without rounding that upright.
#[test]
fn rounding_the_upright_between_unequal_rims_matches_its_mirror() {
    for sign in [1.0, -1.0] {
        let mut s = Session::default();
        let (x, y) = (50.0 * sign, 25.71150438746157);
        let points = [[0.0, 0.0], [x, 0.0], [x, y], [30.64177772475912 * sign, y]];
        run(&mut s, "sketch.create", json!({"plane":"XY", "name":"S"}));
        run(&mut s, "sketch.line", json!({"points":points,"closed":true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"S","distance":12,"operation":"new","body_name":"P"}));
        for (z, radius) in [(12.0, 5.0), (0.0, 2.5)] {
            let edges = [
                [25.0 * sign, 0.0, z],
                [x, 12.855752193731, z],
                [40.32088886238 * sign, 25.711504387462, z],
                [15.32088886238 * sign, 12.855752193731, z],
            ];
            run(&mut s, "solid.fillet", json!({"body":"P","edges":edges,"radius":radius,"tangent_chain":false}));
        }
        let before = valid_volume(&mut s, "P");
        assert!((before - 9862.91765538943).abs() < 1e-6, "{sign}: {before}");
        let out = run(&mut s, "solid.fillet", json!({"body":"P","edges":[[x,y,4.75]],"radius":5,"tangent_chain":true}));
        assert_eq!(out["picks"][0]["edge"], "F2:side:l2|F2:side:l3");
        let after = valid_volume(&mut s, "P");
        assert!((after - 9810.03575138295).abs() < 1e-6, "{sign}: {after}");
        let area = run(&mut s, "inspect.measure", json!({}))["total"]["area_mm2"].as_f64().unwrap();
        assert!((area - 2918.10614659325).abs() < 1e-6, "{sign}: {area}");
    }
}

/// #43664. A 30 x 20 x 12 block with a 4 mm hole, its top rim rounded 5 and its bottom rim 2.5, and
/// then its uprights rounded 5 one Fillet after another, each of which blends the earlier rounds
/// again. The rims take what the closed form at solidcore-ops' `uprights_between_rims` gives, and
/// every upright the same 52.881904 mm3 more, whichever comes first and however many stand already.
#[test]
fn uprights_between_unequal_rims_one_fillet_after_another() {
    use std::f64::consts::PI;
    let (k, t) = (1.0 - PI / 4.0, 5.0 / 3.0 - PI / 2.0);
    let rims = |a: f64, b: f64| 12.0 * (600.0 - 4.0 * PI) - 100.0 * k * (a * a + b * b) + 4.0 * t * (a * a * a + b * b * b);
    let zone = |r: f64| 25.0 * r - 10.0 * k * r * r + t * r * r * r;
    let corner = k * (zone(5.0) + zone(2.5) + 25.0 * 4.5);
    assert!((corner - 52.881904).abs() < 1e-6, "{corner}");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":30,"width":20,"height":12,"body_name":"P"}));
    run(&mut s, "solid.cylinder", json!({"base":[15,10,-1],"radius":2,"height":14,"operation":"cut","targets":["P"]}));
    for (z, radius) in [(12.0, 5.0), (0.0, 2.5)] {
        let edges = [[15.0, 0.0, z], [30.0, 10.0, z], [15.0, 20.0, z], [0.0, 10.0, z]];
        run(&mut s, "solid.fillet", json!({"body":"P","edges":edges,"radius":radius,"tangent_chain":false}));
    }
    let mut want = rims(5.0, 2.5);
    let got = valid_volume(&mut s, "P");
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
    for [x, y] in [[30, 20], [0, 0], [0, 20], [30, 0]] {
        run(&mut s, "solid.fillet", json!({"body":"P","edges":[[x,y,4.75]],"radius":5,"tangent_chain":true}));
        want -= corner;
        let got = valid_volume(&mut s, "P");
        assert!((got - want).abs() < 1e-6, "{x} {y}: {got} against {want}");
    }
}

/// The equal-area G2 section has a 2 mm footprint but a minimum curvature radius
/// about 1.2072 mm. The top loop's rolling ball cannot fit at r2; its refusal
/// must retain that bound without offering it as a size that builds.
#[test]
fn sequential_g2_box_rounds_name_a_bound_without_offering_a_fit() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.center", json!({"center":[0,0], "corner":[30,15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":20, "body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"edges":[[-30,-15,10],[-30,15,10],[30,-15,10],[30,15,10]], "radius":2, "type":"curvature"}));
    // Four equal-area sections, extruded 20 mm, remove 80 (1-pi/4) r².
    let want = 36000.0 - 320.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    assert!((valid_volume(&mut s, "Block") - want).abs() < 0.01);
    let before = s.doc.to_json();
    let error = s.execute("solid.fillet", &json!({"edges":[[0,-15,20]], "radius":2, "type":"curvature"})).unwrap_err();
    assert_eq!(error.largest_fit(), None, "{error}");
    let error = error.to_string();
    assert!(!error.contains("largest radius that fits"), "{error}");
    let marker = "the geometry limits the radius to ";
    let size: f64 = error.split_once(marker).unwrap_or_else(|| panic!("{error}")).1.split_whitespace().next().unwrap().parse().unwrap();
    assert!(size > 1.0 && size < 1.3, "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert!((valid_volume(&mut s, "Block") - want).abs() < 0.01);
}

/// A round that builds takes material off and leaves a valid body; one the kernel can't build is
/// refused in the app's own words, never with a bare blend status.
fn rounds_or_says_why(s: &mut Session, body: &str, params: Value) {
    let before = valid_volume(s, body);
    match s.execute("solid.fillet", &params) {
        Ok(_) => {
            let after = valid_volume(s, body);
            assert!(after < before, "{after} vs {before}");
        }
        Err(e) => {
            let e = e.to_string();
            assert!(!e.contains("status 1001") && !e.contains("Fillet Corner Error"), "{e}");
        }
    }
}

/// A 4 mm round on a block's top edge where a 10 mm boss stands across that edge (its axis 1 mm
/// inside it) runs along the edge and ends at the boss wall. Today SMLib's corner fails
/// ("Fillet Corner Error: Corner Geometry Computation Failure", status 1001)
/// ([T-95](https://tickets.solidcraft.io/t/95), #17590).
#[test]
fn a_round_on_an_edge_a_boss_stands_across_ends_at_the_boss() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 25, "corner": [-35, -20, 0], "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, -19, 23], "operation": "join", "targets": ["Block"]}));
    rounds_or_says_why(&mut s, "Block", json!({"edges": [[-25, -20, 25]], "radius": 4}));
}

/// A 6 mm round on the circle where a 120 mm tube stands on its 180 mm flange, picked across
/// from a 22 mm pipe that straddles the tube's wall. The cylinder's seam, 0.6131 radians from
/// +X, splits the tube's wall and its rim there; it is the surface's parameterisation, not an
/// edge of the part, so the round follows the rim across it with the tangent chain on or off.
/// Both rounds stop at the pipe's sharp crossings
/// ([T-96](https://tickets.solidcraft.io/t/96), #17591, #26811).
#[test]
fn a_tube_to_flange_round_crosses_the_tube_seam_with_the_tangent_chain() {
    use std::f64::consts::{FRAC_PI_2, TAU};

    let (tube_radius, pipe_radius, pipe_offset, round_radius) = (60.0_f64, 11.0_f64, 66.0_f64, 6.0);
    // At radius r, the pipe covers angles within
    // acos((r² + offset² − pipe_radius²) / (2 · r · offset)) of +X.
    let steps = 20_000;
    let step = FRAC_PI_2 / f64::from(steps);

    for tangent_chain in [false, true] {
        let mut session = Session::default();
        let s = &mut session;
        run(s, "solid.cylinder", json!({"diameter": 180, "height": 6, "body_name": "Flange"}));
        run(s, "solid.cylinder", json!({"diameter": 120, "height": 80, "operation": "join", "targets": ["Flange"]}));
        run(s, "solid.cylinder", json!({"diameter": 22, "height": 74, "base": [66, 0, 6], "operation": "join", "targets": ["Flange"]}));
        let before = valid_volume(s, "Flange");
        let mut fillet = json!({"edges": [[-60, 0, 6]], "radius": 6});
        if !tangent_chain {
            fillet["tangent_chain"] = Value::Bool(false);
        }
        run(s, "solid.fillet", fillet);
        let added = valid_volume(s, "Flange") - before;

        // The circular section adds height R(1 − sin t) at r = tube_radius + R(1 − cos t).
        // Integrate height × r × angular span × dr, where dr = R sin t dt.
        let expected = (0..steps)
            .map(|i| {
                let t = (f64::from(i) + 0.5) * step;
                let r = tube_radius + round_radius * (1.0 - t.det_cos());
                let blocked = ((r * r + pipe_offset * pipe_offset - pipe_radius * pipe_radius) / (2.0 * r * pipe_offset)).det_acos();
                let span = TAU - 2.0 * blocked;
                r * span * round_radius * (1.0 - t.det_sin()) * round_radius * t.det_sin()
            })
            .sum::<f64>()
            * step;
        assert!((added - expected).abs() < 1e-3, "tangent_chain = {tangent_chain}: {added} vs {expected}");
    }
}

/// A 1.5 mm round on the vertical edge of a shallow (about 176°) outline corner where a pocket's
/// wall starts, so the edge ends on the pocket's floor, runs up to that floor. Without the pocket
/// it builds. With it the tangent chain takes the pocket wall's edge above the floor too, and the
/// two rounds meet at the floor in a step, which now builds (it previously failed with
/// "Fillet Corner Error: Unable to Make Topology", status 1001)
/// ([T-103](https://tickets.solidcraft.io/t/103), #17600).
#[test]
fn a_round_on_an_outline_edge_ending_at_a_pocket_floor_builds() {
    let mut s = outline_with_pocket();
    rounds_or_says_why(&mut s, "Plate", json!({"edges": [[300, 150, 10]], "radius": 1.5}));
}

/// The plate of the test above: a shallow (about 176°) outline corner at (300, 150), its vertical
/// edge split at z = 25 by a pocket's floor, the pocket's wall on x = 300.
fn outline_with_pocket() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [500, 0], [500, 150], [300, 150], [100, 135], [0, 135]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 40, "body_name": "Plate"}));
    // 15 deep from the top, one wall on x = 300, open through the side at y = 150.
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20, "center": [330, 137, 35], "operation": "cut", "targets": ["Plate"]}));
    s
}

/// The lower shallow corner and upper pocket-wall corner have different sections.
/// Their upright rails are parallel; each round ends on the floor at z = 25,
/// where the exact intersection trims their two end ribs into a closed step.
#[test]
fn two_rounds_side_by_side_at_a_pocket_floor_corner_build_a_closed_step() {
    // Shoelace area of the outline: 500*150 - 100*15 - 200*15/2 = 72000.
    // The pocket removes 60*28*15 (its last 2 mm extend outside the outline).
    // For exterior turn t, a circular round removes a tangent triangle less
    // its circular sector: A(t) = r² (tan(t/2) - t/2).
    // Below the floor t = atan(15/200), above it t = pi/2 + atan(15/200).
    // Both sections are constant along Z, for 25 and 15 mm respectively.
    // The separating plane has zero volume: no extra corner term is needed.
    let phi = (15.0_f64 / 200.0).det_atan();
    let area = |turn: f64| 1.5 * 1.5 * ((turn / 2.0).det_tan() - turn / 2.0);
    let expected = 72000.0 * 40.0 - 60.0 * 28.0 * 15.0 - 25.0 * area(phi) - 15.0 * area(std::f64::consts::FRAC_PI_2 + phi);
    let mut volumes = Vec::new();
    for tangent_chain in [true, false] {
        let mut s = outline_with_pocket();
        let edges = if tangent_chain { json!([[300, 150, 10]]) } else { json!([[300, 150, 10], [300, 150, 32]]) };
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1.5, "tangent_chain": tangent_chain}));
        let actual = valid_volume(&mut s, "Plate");
        volumes.push(actual);
        assert!((actual - expected).abs() < 1e-6, "{actual} vs {expected}");
        let measured = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(measured["body_count"], 1);
        assert_eq!(measured["bodies"][0]["closed"], true);
        assert_eq!(measured["bodies"][0]["kernel"]["shells"], 1);
        assert_eq!(measured["bodies"][0]["notes"], json!([]));
        let listed = run(&mut s, "model.faces", json!({"body": "Plate"}));
        let faces = listed["faces"].as_array().unwrap();
        assert_eq!(faces.iter().filter(|f| f["surface_type"] == "cylinder").count(), 2);
        // Centres are intersections of the inward support offsets by r.
        // Below: y = 150-r; above: x = 300-r. The shared sloping
        // support is y = 0.075*x + 127.5, offset by r*sqrt(1+0.075²).
        let slope = 15.0_f64 / 200.0;
        let offset = 1.5 * (1.0 + slope * slope).sqrt();
        let mut centres: Vec<_> = faces
            .iter()
            .filter(|f| f["surface_type"] == "cylinder")
            .map(|f| {
                let origin = &f["cylinder"]["origin"];
                [origin[0].as_f64().unwrap(), origin[1].as_f64().unwrap()]
            })
            .collect();
        centres.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let expected_centres = [[298.5, slope * 298.5 + 127.5 - offset], [(148.5 - 127.5 + offset) / slope, 148.5]];
        for (actual, expected) in centres.iter().zip(expected_centres) {
            for i in 0..2 {
                assert!((actual[i] - expected[i]).abs() < 1e-8, "{actual:?} vs {expected:?}");
            }
        }
        for face in faces {
            match face["surface_type"].as_str().unwrap() {
                "plane" => {}
                "cylinder" => {
                    let cylinder = &face["cylinder"];
                    assert!((cylinder["radius"].as_f64().unwrap() - 1.5).abs() < 1e-9);
                    let axis = cylinder["axis"].as_array().unwrap();
                    assert!(axis[0].as_f64().unwrap().abs() < 1e-9);
                    assert!(axis[1].as_f64().unwrap().abs() < 1e-9);
                    assert!((axis[2].as_f64().unwrap().abs() - 1.0).abs() < 1e-9);
                }
                other => panic!("unexpected step face: {other}"),
            }
        }
    }
    assert!((volumes[0] - volumes[1]).abs() < 1e-6, "{volumes:?}");
}

/// A cylinder of diameter `d` and height `h` with a square notch cut into its top rim (4.8 x 4.8
/// for d = 40, scaled with d), its top face's outer loop rounded with radius `r`. Returns the
/// volume before and after the round.
fn notched_rim_round(d: f64, h: f64, r: f64) -> (f64, f64) {
    let k = d / 40.0;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": d, "height": h, "operation": "new", "body_name": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "NotchSketch1", "offset": h}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0.0, 20.0 * k], "corner": [2.4 * k, 22.4 * k]}));
    run(&mut s, "sketch.finish", json!({}));
    let notch = json!({"sketch": "NotchSketch1", "distance": 20.0 * k, "direction": "negative", "operation": "cut", "targets": ["Base"]});
    run(&mut s, "solid.extrude", notch);
    let measure = |s: &mut Session| {
        let value = run(s, "inspect.measure", json!({}));
        assert_eq!(value["body_count"], 1, "{value}");
        assert_eq!(value["bodies"][0]["closed"], true, "{value}");
        assert_eq!(value["bodies"][0]["notes"], json!([]), "{value}");
        let state = s.model.state();
        let body = &state.body("Base").unwrap().body;
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        value["total"]["volume_mm3"].as_f64().unwrap()
    };
    let before = measure(&mut s);
    let rim = [-18.7938524157 * k, -6.84040286651 * k, h];
    let edges = json!([rim, [2.4 * k, 18.8 * k, h], [-2.4 * k, 18.8 * k, h], [0.0, 17.6 * k, h]]);
    let out = s.execute("solid.fillet", &json!({"edges": edges, "radius": r, "body": "Base"}));
    if let Err(e) = out {
        panic!("d {d} h {h} r {r}: {e}");
    }
    (before, measure(&mut s))
}

/// #18543: the top loop of a cylinder with a square notch in its rim (the rim, then in and out
/// around the notch) is rounded, at the sizes it was refused at with "the fillet is larger than
/// the faces beside its edges allow; no smaller radius builds either". A convex round of radius r
/// along a loop of length L takes (1 - pi/4) r^2 L; the loop is the rim less the notch's mouth
/// plus the notch's three walls, about 2 pi R + 4.7 k for notch scale k.
/// (A long thin one, d 1 x 1000, is still refused: "the rounds would leave openings".)
#[test]
fn issue18543_the_top_loop_of_a_cylinder_with_a_notch_in_its_rim_is_rounded() {
    for (d, h, r) in [(40.0, 60.0, 1.0), (40.0, 60.0, 0.3), (3.0, 4.5, 0.075), (1.0, 1.5, 0.025), (1200.0, 1800.0, 30.0)] {
        let (before, after) = notched_rim_round(d, h, r);
        let k = d / 40.0;
        let full = (1.0 - std::f64::consts::FRAC_PI_4) * r * r * (std::f64::consts::PI * d + 4.7 * k);
        let taken = before - after;
        assert!(taken > 0.5 * full && taken < 1.2 * full, "d {d} h {h} r {r}: took {taken} of about {full}");
    }
}

/// #15487: a 50 x 50 x 10 block with a 40 x 40 pocket 8 deep (floor at z = 2), its four upright
/// pocket corners rounded 2 mm, then the floor's whole edge loop (four walls and the four corner
/// arcs) rounded 3 mm, larger than the corners. It was refused; it builds one valid body. The R2
/// corners add 4 · (1 − π/4) · 2² · 8; the R3 floor round adds (1 − π/4) · 3² along each wall's
/// 36 mm straight run, and less than that along the four arcs (π mm of floor edge each), whose
/// section turns about a centre inside the pocket.
#[test]
fn a_pocket_floor_round_larger_than_its_corner_rounds_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-25, -25, 0], "length": 50, "width": 50, "height": 10, "body_name": "Body1"}));
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 2], "length": 40, "width": 40, "height": 9, "operation": "cut", "targets": ["Body1"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[-20, -20, 6], [20, -20, 6], [20, 20, 6], [-20, 20, 6]], "radius": 2}));
    let section = |r: f64| (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    let corners = valid_volume(&mut s, "Body1");
    assert!((corners - (12200.0 + 4.0 * section(2.0) * 8.0)).abs() < 1e-6, "{corners}");
    // The floor's edges: mid-wall points, and the middle of each corner arc (centre 2 in from
    // both walls, so 2 − √2 in from each wall).
    let (a, m) = (20.0 - 2.0 + std::f64::consts::SQRT_2, 20.0);
    let floor = [[-m, 0.0], [0.0, m], [m, 0.0], [0.0, -m], [-a, -a], [a, -a], [a, a], [-a, a]].map(|[x, y]| json!([x, y, 2.0]));
    run(&mut s, "solid.fillet", json!({"body": "Body1", "radius": "3 mm", "edges": floor}));
    let added = valid_volume(&mut s, "Body1") - corners;
    let (walls, arcs) = (4.0 * 36.0 * section(3.0), 4.0 * std::f64::consts::PI * section(3.0));
    assert!(added > walls && added < walls + arcs, "{added}: walls {walls}, arcs at most {arcs}");
}

/// A 2 thick wall, 30 x 2 x 10: past 1 mm its two top edges' rounds overlap on the 2 wide top.
fn wall() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name":"top_radius", "expression":"0.5 mm"}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Wall"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0], "p1":[30,2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"Wall"}));
    s
}

/// #17926: a fillet the kernel refuses fails with the kernel call's stable code beside its
/// error, a kernel kind (not one the operations library decided). The same failure, from a new
/// fillet or from an existing one whose parameter changed, has the same code, in the command's
/// error and in the timeline's result; a fillet that builds has none.
#[test]
fn a_refused_fillet_carries_the_kernel_calls_code() {
    let mut s = wall();
    let edges = json!([[15, 0, 10], [15, 2, 10]]);
    let e = s.execute("solid.fillet", &json!({"edges":edges, "radius":"1.5 mm"})).unwrap_err();
    let code = e.error_code().cloned().unwrap_or_else(|| panic!("no code: {e}"));
    assert_ne!(code.kind, 0, "{code}");
    assert_eq!(code.call, "blend", "{code}");

    let out = run(&mut s, "solid.fillet", json!({"edges":edges, "radius":"top_radius"}));
    let id = out["feature"].as_u64().unwrap();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature":id}));
    assert!(inspected["error"].is_null() && inspected.get("error_code").is_none(), "{inspected}");
    s.execute("parameters.change", &json!({"name":"top_radius", "expression":"1.8 mm"})).ok();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature":id}));
    assert!(inspected["error"].is_string(), "{inspected}");
    let timeline_code = &inspected["error_code"];
    assert_eq!(timeline_code["call"], code.call.as_str(), "{inspected}");
    assert_eq!(timeline_code["kind"], code.kind, "{inspected}");
    assert_eq!(timeline_code["operation"], code.operation.as_str(), "{inspected}");
    let doc = run(&mut s, "document.inspect", json!({"timeline":"summary"}));
    let row = doc["timeline"].as_array().unwrap().iter().find(|r| r["id"] == id).cloned().unwrap();
    assert_eq!(&row["error_code"], timeline_code, "{row}");
}

/// #22148: a failure's code carries its class into the timeline JSON. A can (a cylinder of radius
/// 10, open at its top) shelled thicker than its radius is refused by the operations library
/// itself, before the kernel builds anything ("the wall may be too thick: no room for a cavity
/// could be shown inside the body", kind 0, `NoRoom`); solidcore classes only its own errors, so
/// the class is `unclassed`, in the command's error and in the timeline JSON, in full and in
/// short. (The
/// kernel's classes reach the code through the same copy: `solidcraft_kernel::failure`'s tests.)
#[test]
fn a_failures_class_reaches_the_timeline_json() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name":"wall", "expression":"2 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Can"}));
    let before = s.doc.as_ref().clone();
    let e = s.execute("solid.shell", &json!({"faces": [[0, 0, 20]], "thickness": 12})).unwrap_err();
    let code = e.error_code().cloned().unwrap_or_else(|| panic!("no code: {e}"));
    assert_eq!((code.kind, code.operation.as_str()), (0, "NoRoom"), "{code}: {e}");
    assert_eq!(code.class, "unclassed", "{code}: {e}");

    let mut s = Session::new(before);
    let out = run(&mut s, "solid.shell", json!({"faces": [[0, 0, 20]], "thickness": "wall"}));
    let id = out["feature"].as_u64().unwrap();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature":id}));
    assert!(inspected["error"].is_null() && inspected.get("error_code").is_none(), "{inspected}");
    s.execute("parameters.change", &json!({"name":"wall", "expression":"12 mm"})).ok();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature":id}));
    assert_eq!(inspected["error_code"], json!({"call": code.call, "kind": 0, "operation": "NoRoom", "class": "unclassed"}), "{inspected}");
    for detail in [json!(true), json!("summary")] {
        let doc = run(&mut s, "document.inspect", json!({"timeline":detail}));
        let row = doc["timeline"].as_array().unwrap().iter().find(|r| r["id"] == id).cloned().unwrap();
        assert_eq!(row["error_code"], inspected["error_code"], "{detail}: {row}");
    }
    // a kernel class reaches the reply as the code names it, never as `unclassed`
    for class in ["refusal", "defect", "port_failure"] {
        let code = solidcraft_kernel::ErrorCode { call: "blend".into(), kind: 6, operation: "blend::op".into(), class: class.into() };
        let reply = crate::schema::inspect::ErrorCodeReply::from(&code);
        assert_eq!(json!(reply)["class"], class);
    }
}

/// The application checks surface regularity as well as closure. The three-sided end of
/// this inside round must be a trimmed plane even where its arc is tangent to a side.
#[test]
fn inside_round_at_a_pocket_opening_passes_the_face_geometry_check() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":75,"width":75,"height":75,"body_name":"Block"}));
    let mut edges = Vec::new();
    for a in [0.0, 75.0] {
        for b in [0.0, 75.0] {
            edges.extend([[37.5, a, b], [a, 37.5, b], [a, b, 37.5]]);
        }
    }
    run(&mut s, "solid.fillet", json!({"body":"Block","edges":edges,"radius":5}));
    run(&mut s, "solid.box", json!({"length":65,"width":65,"height":65,"corner":[5,0,5],"body_name":"Pocket"}));
    run(&mut s, "solid.combine", json!({"target":"Block","tools":["Pocket"],"operation":"cut"}));
    let measure = |s: &mut Session| run(s, "inspect.measure", json!({"bodies":["Block"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let before = measure(&mut s);
    run(&mut s, "solid.fillet", json!({"body":"Block","edges":[[5,32.5,5]],"radius":2}));
    let gained = measure(&mut s) - before;
    assert!((gained - 65.0 * (4.0 - std::f64::consts::PI)).abs() < 1e-5, "{gained}");
}

/// #2663: three equal rounds meeting at one box corner remove three quarter-square
/// strips and the part of the corner cube outside the remaining spherical octant.
#[test]
fn three_rounds_at_one_box_corner_have_the_analytic_volume() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":30,"width":20,"height":15,"corner":[0,0,0],"body_name":"Block"}));
    run(&mut s, "solid.fillet", json!({"body":"Block","edges":[[15,0,0],[0,10,0],[0,0,7.5]],"radius":2}));
    let pi = std::f64::consts::PI;
    let r = 2.0_f64;
    let expected = 9000.0 - (65.0 - 3.0 * r) * r * r * (1.0 - pi / 4.0) - r * r * r * (1.0 - pi / 6.0);
    let measured = valid_volume(&mut s, "Block");
    assert!((measured - expected).abs() < 1e-6, "{measured} vs {expected}");
    let result = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(result["bodies"][0]["closed"], true);
    assert_eq!(result["bodies"][0]["face_types"]["cylinder"], 3);
    assert_eq!(result["bodies"][0]["face_types"]["sphere"], 1);
}

/// The design of `curvature-fillet-drafted-corner-0.67.1.sc` (the kernel case
/// fillets/cov-fillet-g2-oblique-three-edge-corner): a 30 x 20 rectangle extruded 10 with a 15
/// degree inward taper, so its top is inset by `t = 10 tan 15° = 2.679` on every side; the three
/// edges at the top corner `v = (t, t, 10)` (the top front edge, the top left edge and the
/// drafted edge running down to the origin) rounded 2 as a curvature-continuous fillet. Three
/// rounded edges meet at `v`, an oblique convex corner, so it is set back by the default
/// `1.5 r = 3` and filled G2.
fn drafted_block_corner_rounded(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    for points in [[[0, 0], [30, 0]], [[30, 0], [30, 20]], [[30, 20], [0, 20]], [[0, 20], [0, 0]]] {
        run(s, "sketch.line", json!({"points": points}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "taper": "-15 deg"}));
    let t = 10.0 * 15f64.to_radians().det_tan();
    run(s, "solid.fillet", json!({"edges": [[15.0, t, 10.0], [t, 10.0, 10.0], [t / 2.0, t / 2.0, 5.0]], "radius": 2, "type": "curvature"}));
}

/// The jumps a curvature fillet's G2 corner is held to, as the kernel's own G2 corner tests hold
/// it (`corner_g2_tests`): solidcore's setback fill meets its neighbours to the second order
/// exactly, so clear of the hole's corners its jumps are rounding (about 1e-13); 1e-9 leaves room
/// for that and fails a fitted patch (jumps of 1e-4 and up) and a corner only tangent to its
/// rounds (about 1 / r). At every station, the hole's corners too, the jump is within the G2
/// corner's own tolerance `CURVATURE_SHARE / r = 5e-3 / 2`, which the fillet checks before it
/// takes solidcore's corner.
const G2_CORNER_EXACT_JUMP: f64 = 1e-9;
const G2_CORNER_JUMP_AT_R2: f64 = 5e-3 / 2.0;

/// Body1's smooth seams (faces meeting at under 1°: each round with its faces, and the corner
/// with the rounds, the faces and itself; the block's sharp edges are left out), measured as
/// `corner_g2_tests::corner_seams` measures them: 65 stations each, a station clear of the
/// hole's corners when it is at least 15% of its side from an end where the corner's boundary
/// turns (a side runs on through an end where a seam continues it smoothly). Returns the worst
/// curvature jump at any station, the worst clear of the corners, and how many stations are
/// clear.
fn body1_smooth_seam_jumps(s: &Session) -> (f64, f64, usize) {
    let state = s.model.state();
    let body = &state.body("Body1").unwrap().body;
    let tolerances = crate::kernel::ContinuityTolerances { gap_mm: 1e-3, angle_deg: 1.0, curvature_per_mm: 1e-6, ..Default::default() };
    let report = crate::kernel::seam_diagnostics(body, &[], 65, tolerances).unwrap();
    assert_eq!(report.unmeasured, 0, "every seam is measured");
    let seams: Vec<_> = report.seams.iter().filter(|s| s.normal_angle_deg.value < 1.0).collect();
    assert!(seams.iter().all(|s| s.points.len() == 65), "every station of a smooth seam is taken");
    // Each seam's two ends: where, the direction it leaves them in, and its length.
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let dist = |a: [f64; 3], b: [f64; 3]| dot(sub(a, b), sub(a, b)).sqrt();
    let unit = |a: [f64; 3]| {
        let l = dot(a, a).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let ends_of = |pts: &[Vec3]| {
        let at = |k: usize| <[f64; 3]>::from(pts[k]);
        let (p0, p1) = (at(0), at(pts.len() - 1));
        (p0, unit(sub(at(1), p0)), p1, unit(sub(at(pts.len() - 2), p1)))
    };
    let ends: Vec<([f64; 3], [f64; 3], f64)> = seams
        .iter()
        .flat_map(|s| {
            let (p0, d0, p1, d1) = ends_of(&s.points);
            [(p0, d0, s.length), (p1, d1, s.length)]
        })
        .collect();
    let turns = |p: [f64; 3], d: [f64; 3]| {
        ends.iter().any(|(q, e, _)| dist(*q, p) < 1e-6 && dist(d, *e) > 1e-6 && dot(d, *e) > -0.9998 && dot(d, *e) < 0.9998)
    };
    let beyond = |p: [f64; 3], d: [f64; 3]| {
        ends.iter().filter(|(q, e, _)| dist(*q, p) < 1e-6 && dot(d, *e) <= -0.9998).map(|(_, _, l)| *l).fold(0.0, f64::max)
    };
    let (mut all, mut clear, mut n) = (0.0f64, 0.0f64, 0usize);
    for s in &seams {
        let (p0, d0, p1, d1) = ends_of(&s.points);
        let (c0, c1) = (turns(p0, d0), turns(p1, d1));
        let (l0, l1) = (if c0 { 0.0 } else { beyond(p0, d0) }, if c1 { 0.0 } else { beyond(p1, d1) });
        let side = s.length + l0 + l1;
        for st in &s.stations {
            all = all.max(st.curvature_jump_per_mm);
            let along = st.edge_fraction * s.length;
            if !(c0 || c1) || (l0 + along).min(l1 + s.length - along) >= 0.15 * side {
                clear = clear.max(st.curvature_jump_per_mm);
                n += 1;
            }
        }
    }
    (all, clear, n)
}

fn body1_faces(s: &mut Session) -> u64 {
    run(s, "inspect.measure", json!({"bodies": ["Body1"]}))["bodies"][0]["faces"].as_u64().unwrap()
}

/// #34121: the SolidCraft 0.67.1 release CLI (`--param-check strict`) saved
/// `curvature-fillet-drafted-corner-0.67.1.sc` from [`drafted_block_corner_rounded`]. 0.67.1
/// filled the corner with the patch it fits to the hole: 10 faces (6 planes, 3 rounds, 1 patch),
/// 4732.056248097208 mm3, the patch only tangent to its neighbours (its curvature jumps by up to
/// 2.25e-2 /mm across them, and by 3.0e-3 clear of the hole's corners, past the 1e-4 a fitted
/// patch's jumps start at: G1). This build fills a curvature fillet's corner with solidcore's own
/// G2 setback fill (the blend family's pending result version,
/// `blend-curvature-corner-setback-fill.txt`), so the saved corner is not this build's result:
/// opened, the design is shown as saved, the rebuild says the body came out differently and keeps
/// it as saved, and Undo shows it rebuilt, as the design built fresh here: the fill's 2n = 6
/// faces (a setback patch per round and three interior parts) in place of the one patch, so 15
/// faces, G2 across every seam (within [`G2_CORNER_EXACT_JUMP`] clear of the hole's corners,
/// [`G2_CORNER_JUMP_AT_R2`] at them; measured, 2.8e-13 at most), and 4731.954353652 mm3.
///
/// The change in volume is bounded by the corner's setback region. Both corners fill the same
/// hole: the rounds are set back the same 3 along each edge from `v`, so beyond the three section
/// planes `(p - v)·e_i = 3` (`e_i` the edges' unit directions from `v`) the two bodies are the
/// same rounds and faces, and inside them each holds part of the block's corner
/// `R = {v + Σ a_k e_k : a_k >= 0, (Σ a_k e_k)·e_i <= 3}`. In the edges' coordinates `a`, `R` is
/// the polytope `a >= 0, G a <= 3` (`G` the edges' Gram matrix: `e_1·e_2 = 0`,
/// `e_1·e_3 = e_2·e_3 = -t / |(t, t, 10)| = -0.25056`), whose eight vertices are 0, 3 on each
/// axis, (3, 3, 0), (4.0030, 0, 4.0030), (0, 4.0030, 4.0030) and (4.2904, 4.2904, 5.1500), of
/// volume 49.799; mapped by the edges (`|det E| = 10 / |(t, t, 10)| = 0.93511`) that is 46.568
/// mm3. So the bodies differ by less than 46.568 mm3, and by more than rounding (1e-6): measured,
/// the fill holds 0.1019 mm3 less than the patch. The rebuilt volume, measured on aarch64 macOS,
/// is pinned to 1e-3 mm3: about a hundredth of that change, with room for another platform's
/// rounding in the fill's solve and its volume integration.
#[test]
fn a_curvature_corner_of_a_drafted_block_saved_by_0_67_1_says_it_came_out_differently() {
    let (saved_volume, rebuilt_volume) = (4732.056248097208, 4731.954353652);
    let region = 46.568;
    let mut fresh = Session::default();
    drafted_block_corner_rounded(&mut fresh);
    let now = valid_volume(&mut fresh, "Body1");
    let (all, clear, n) = body1_smooth_seam_jumps(&fresh);
    eprintln!(
        "built here: {now:.9} mm3 ({:+.6e} from 0.67.1), {} faces; curvature jump {all:.3e} at most, {clear:.3e} clear of the corners ({n} stations)",
        now - saved_volume,
        body1_faces(&mut fresh)
    );
    assert!((now - saved_volume).abs() > 1e-6 && (now - saved_volume).abs() < region, "the fill differs, within the corner: {now} vs {saved_volume}");
    assert!((now - rebuilt_volume).abs() < 1e-3, "built here: {now} vs {rebuilt_volume}");
    assert_eq!(body1_faces(&mut fresh), 15, "6 planes, 3 rounds and the fill's 6 faces");
    assert!(
        n > 0 && clear <= G2_CORNER_EXACT_JUMP && all <= G2_CORNER_JUMP_AT_R2,
        "G2: {all:.3e} at most, {clear:.3e} clear of the corners over {n} stations"
    );

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/curvature-fillet-drafted-corner-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let shown = valid_volume(&mut opened, "Body1");
    assert!((shown - saved_volume).abs() < 1e-6, "shown as 0.67.1 saved it at first: {shown}");
    assert_eq!(body1_faces(&mut opened), 10, "0.67.1's one fitted patch");
    let (saved_all, saved_clear, _) = body1_smooth_seam_jumps(&opened);
    eprintln!("as 0.67.1 saved it: curvature jump {saved_all:.3e} at most, {saved_clear:.3e} clear of the corners");
    assert!(
        saved_all > G2_CORNER_JUMP_AT_R2 && saved_clear > 1e-4,
        "0.67.1's patch is only tangent to its neighbours: {saved_all:.3e}, {saved_clear:.3e} clear of the corners"
    );
    let said = opened.settle_recheck(true).join(" ");
    eprintln!("said: {said}");
    assert!(said.contains("came out differently") && said.contains("10 faces saved, 15 rebuilt"), "{said}");
    let kept = valid_volume(&mut opened, "Body1");
    assert!((kept - saved_volume).abs() < 1e-6, "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = valid_volume(&mut opened, "Body1");
    assert!((rebuilt - now).abs() < 1e-6, "rebuilt as built here: {rebuilt} vs {now}");
    assert_eq!(body1_faces(&mut opened), 15, "rebuilt: the fill's 6 faces");
    let (all, clear, n) = body1_smooth_seam_jumps(&opened);
    assert!(
        n > 0 && clear <= G2_CORNER_EXACT_JUMP && all <= G2_CORNER_JUMP_AT_R2,
        "rebuilt, G2: {all:.3e} at most, {clear:.3e} clear of the corners over {n} stations"
    );
}

/// A block of 60 x 40 x 20 with a pocket of 30 x 20 x 10 in its top, and curvature rounds of 2 mm
/// on the three edges at the pocket's bottom corner (45, 30, 10).
fn pocket_corner_rounded() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "Body1"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 15, "corner": [15, 10, 10], "body_name": "Pocket"}));
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Pocket"], "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 30, 10], [45, 20, 10], [45, 30, 15]], "radius": 2, "type": "curvature"}));
    s
}

/// #34784: after a curvature corner in a pocket, the outer wall at x = 0 still moves and drafts.
/// Nothing at the corner moves, so each step adds or takes off its own slab or wedge exactly, as
/// it does on the block without the rounds, and the corner stays the exact G2 fill:
/// - Offset Face by 2 or -2, or Transform Face by 2 along -x: 2 x 40 x 20 = 1600 mm3 more or less;
/// - Draft about the bottom, or Transform Face turned about the wall's bottom edge, 1 in 10: the
///   wall is 2 further in at the top, 20 up, so a wedge of 2 x 20 / 2 x 40 = 800 mm3 less.
///
/// The filleted block's own volume: the block less its pocket, 48000 - 6000 = 42000. The rounds
/// are set back 1.5 r = 3 along each edge, so past that they are prisms of the section's area,
/// (1 - pi/4) r^2 (the section adds what the circle's does), over 27 + 17 + 7 = 51 mm of edge.
/// What the corner's fill adds lies in the cube of side 3 at the corner: between 0 and 27 mm3.
#[test]
fn a_wall_moves_and_drafts_after_a_curvature_corner_in_a_pocket() {
    let mut s = pocket_corner_rounded();
    let whole = valid_volume(&mut s, "Body1");
    let corner = whole - 42_000.0 - (4.0 - std::f64::consts::PI) * 51.0;
    eprintln!("rounded pocket corner: {whole:.9} mm3, of it the corner's fill {corner:.6}");
    assert!(corner > 0.0 && corner < 27.0, "the corner's fill adds {corner}");
    let holds_g2 = |s: &mut Session, step: &str| {
        assert_eq!(body1_faces(s), 20, "{step}: the block's 6 planes, the pocket's 5, 3 rounds and the fill's 6 faces");
        let (all, clear, n) = body1_smooth_seam_jumps(s);
        eprintln!("{step}: curvature jump {all:.3e} at most, {clear:.3e} clear of the corners ({n} stations)");
        assert!(n > 0 && clear <= G2_CORNER_EXACT_JUMP && all <= G2_CORNER_JUMP_AT_R2, "{step}: G2: {all:.3e} at most, {clear:.3e} clear");
    };
    holds_g2(&mut s, "fillet");
    let wall = json!([0, 20, 8]);
    for (step, command, params, change) in [
        ("offset 2", "solid.offset_face", json!({"body": "Body1", "faces": [wall], "distance": 2}), 1600.0),
        ("offset -2", "solid.offset_face", json!({"body": "Body1", "faces": [wall], "distance": -2}), -1600.0),
        ("draft", "solid.draft", json!({"body": "Body1", "faces": [wall], "neutral": "XY", "angle": "atan(0.1)"}), -800.0),
        ("move", "solid.transform_face", json!({"body": "Body1", "face": wall, "translate": [-2, 0, 0]}), 1600.0),
        ("turn", "solid.transform_face", json!({"body": "Body1", "face": wall, "axis": "Y", "angle": "atan(0.1)", "origin": [0, 20, 0]}), -800.0),
    ] {
        run(&mut s, command, params);
        let moved = valid_volume(&mut s, "Body1");
        assert!((moved - whole - change).abs() < 1e-5, "{step}: {moved} is not {whole} {change:+}");
        holds_g2(&mut s, step);
        run(&mut s, "edit.undo", json!({}));
        assert!((valid_volume(&mut s, "Body1") - whole).abs() < 1e-9, "{step}: undone");
    }
}

/// A face the curvature corner does touch, the pocket's floor or its wall at x = 45, cannot be
/// moved: the rounds on it would have to be taken off and put back, and only a circular section
/// is. Offset Face and Draft say so, Transform Face that the face can't be moved by this amount.
/// 0.70.0 refused the same four with its fitted corner (Transform Face in other words, reworded by
/// #36754). The design is left as it was.
#[test]
fn a_face_at_a_curvature_corner_is_refused_and_the_design_kept() {
    let mut s = pocket_corner_rounded();
    let (whole, features) = (valid_volume(&mut s, "Body1"), s.doc.features.len());
    let (floor, wall) = (json!([25, 17, 10]), json!([45, 18, 15]));
    for (command, params, why) in [
        ("solid.offset_face", json!({"body": "Body1", "faces": [floor], "distance": -1}), "to put it back"),
        ("solid.offset_face", json!({"body": "Body1", "faces": [wall], "distance": 1}), "to put it back"),
        ("solid.draft", json!({"body": "Body1", "faces": [wall], "neutral": "XY", "angle": "atan(0.1)"}), "to put it back"),
        ("solid.transform_face", json!({"body": "Body1", "face": wall, "translate": [1, 0, 0]}), "the face can't be moved by this amount"),
    ] {
        let said = s.execute(command, &params).expect_err("a face the rounds roll on").to_string();
        eprintln!("{command} {params}: {said}");
        assert!(said.contains(why), "{command} {params}: {said}");
        assert_eq!(s.doc.features.len(), features, "{command}: no feature is left");
        assert!((valid_volume(&mut s, "Body1") - whole).abs() < 1e-9, "{command}: the body is kept");
    }
}

/// Synthetic 3-edge notch corner case: a 16 mm thick block with a bottom notch (x = 0..16,
/// height 6 mm, top corners R = 2.5) gets R = 1 outline fillets on both front (y = 0) and
/// back (y = 16) faces, then R = 1 fillets on the two straight bottom notch edges along y.
/// The tangent chain passes across the four R = 1 end arcs on the existing R = 1 cylinders
/// and must close cleanly into corner balls rather than refusing as a collapsed offset.
#[test]
fn bottom_notch_edges_fillet_at_matching_radius_between_outline_fillets() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, 0, 0], "length": 36, "width": 16, "height": 20, "body_name": "Block"}));
    // Sketch on y = 16 with x_dir = +X, y_dir = +Z (normal = -Y) so a +16 mm cut spans y = 0..16.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 16, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    let offset = 2.5 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [0.0, 3.5]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0.0, 3.5], "end": [2.5, 6.0], "through": [2.5 - offset, 3.5 + offset]}));
    run(&mut s, "sketch.line", json!({"points": [[2.5, 6.0], [13.5, 6.0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [13.5, 6.0], "end": [16.0, 3.5], "through": [13.5 + offset, 3.5 + offset]}));
    run(&mut s, "sketch.line", json!({"points": [[16.0, 3.5], [16.0, 0.0]]}));
    run(&mut s, "sketch.line", json!({"points": [[16.0, 0.0], [0.0, 0.0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 16, "operation": "cut"}));

    // Step 1: R = 1 notch outline fillets on both y = 0 and y = 16 faces.
    run(&mut s, "solid.fillet", json!({"body": "Block", "edges": [[0.0, 0.0, 1.75], [0.0, 16.0, 1.75]], "radius": 1}));
    let before = volume(&mut s);

    // Step 2: R = 1 on the two straight bottom notch edges along y.
    run(&mut s, "solid.fillet", json!({"body": "Block", "edges": [[0.0, 8.0, 0.0], [16.0, 8.0, 0.0]], "radius": 1}));
    let after = volume(&mut s);
    assert!(after < before, "expected fillet material removal: {after} < {before}");
}

/// #26082: cutting a target with a tab whose rounded rod tongue carries an exact-round cylinder
/// support rotated 90° from the recogniser's x-axis must certify on boolean re-import (one closed
/// body) and match its `solid.mirror` image's volume.
#[test]
fn combine_cut_with_rounded_rod_tongue_tab_certifies_and_matches_mirror() {
    let build_and_cut = |use_mirror: bool| -> (f64, [f64; 3]) {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 4.6, "width": 6.4, "height": 3.0, "corner": [16.5, 5.55, 0.0], "body_name": "Tab"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 1.7, "width": 0.85, "height": 1.7, "corner": [17.95, 4.7, 0.9], "operation": "join", "targets": ["Tab"]}),
        );
        run(
            &mut s,
            "solid.fillet",
            json!({
                "edges": [[19.65, 5.125, 2.6], [17.95, 5.125, 2.6], [17.95, 5.125, 0.9], [19.65, 5.125, 0.9]],
                "radius": "0.85 mm",
                "body": "Tab",
            }),
        );
        run(&mut s, "solid.fillet", json!({"edges": [[18.8, 4.7, 2.6]], "radius": "0.85 mm", "body": "Tab"}));
        let tool_name = if use_mirror {
            let mirrored = run(&mut s, "solid.mirror", json!({"bodies": ["Tab"], "plane": "XZ", "operation": "new_body"}));
            mirrored["created_bodies"][0].as_str().unwrap().to_owned()
        } else {
            "Tab".to_owned()
        };
        run(&mut s, "solid.cylinder", json!({"radius": 14.0, "height": 4.0, "body_name": "Disc"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ear"}));
        run(
            &mut s,
            "sketch.line",
            json!({
                "points": [
                    [8.018636363540313, 11.476126126411692],
                    [16.5, 5.55],
                    [21.1, 5.55],
                    [21.1, -5.55],
                    [16.5, -5.55],
                    [8.018636363540313, -11.476126126411692],
                ],
                "closed": true,
            }),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Ear", "profiles": [0], "operation": "join", "targets": ["Disc"], "distance": "4 mm"}));
        run(&mut s, "solid.combine", json!({"target": "Disc", "tools": [tool_name], "operation": "cut", "keep_tools": true}));
        let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Disc"]}))["bodies"][0].clone();
        assert!(measured["closed"] == true, "the cut result must be closed, mirrored: {use_mirror}");
        let center = [0, 1, 2].map(|i| measured["center_of_mass"][i].as_f64().unwrap());
        (valid_volume(&mut s, "Disc"), center)
    };

    solidcraft_kernel::rigor::following_designs(|| {
        let ((vol, center), (mir_vol, mir_center)) = (build_and_cut(false), build_and_cut(true));
        // The disc and the ear, 4 high, less what the tab takes. The ear's slanted edges touch the disc
        // at (x, y), so the two share the disc's segment beyond that chord. The tab's box only
        // touches the ear; the tongue, 1.7 x 1.7 x 0.85 with every edge rounded 0.85, is half a ball.
        use std::f64::consts::PI;
        let (x, y) = (8.018_636_363_540_313_f64, 11.476_126_126_411_692_f64);
        let ear = (16.5 - x) * (y + 5.55) + 4.6 * 11.1;
        let shared = 14.0 * 14.0 * y.det_atan2(x) - x * y;
        let half_ball = 2.0 / 3.0 * PI * 0.85 * 0.85 * 0.85;
        let want = 4.0 * (14.0 * 14.0 * PI - shared + ear) - half_ball;
        // a thousandth of the half ball, 1.2862
        assert!((vol - want).abs() < 1e-3 * half_ball, "expected {want} mm³, got {vol}");
        assert!((vol - mir_vol).abs() < 1e-4, "original volume {vol} must match mirrored volume {mir_vol}");
        // The disc and its ear are the same on both sides of y = 0. The half ball's own centre lies 3/8
        // of its radius inside the ear, so the first cut moves the centre off y = 0 by -0.002354 mm and
        // the mirrored one by as much the other way.
        let off = half_ball * (5.55 - 0.375 * 0.85) / want;
        assert!((center[1] + off).abs() < 1e-6 && (mir_center[1] - off).abs() < 1e-6, "{center:?} and {mir_center:?}, {off} off y = 0");
        assert!((center[0] - mir_center[0]).abs() < 1e-6 && (center[2] - mir_center[2]).abs() < 1e-6, "{center:?} and {mir_center:?}");
    });
}

/// #26081: a revolved stepped shaft whose outer circular shoulder edge is rounded with a radius
/// (`0.6 mm`) that exceeds the narrow planar annulus (`0.59975 mm`) left by an inner concave
/// round (`1.8 mm`) rolls cleanly onto the concave torus instead of failing with a corner
/// geometry error.
#[test]
fn revolved_shaft_shoulder_round_rolls_over_narrow_annulus_onto_torus() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 2.095], [0, 2.095], [0, 4.49475], [-6, 4.49475], [-6, 0]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "x", "angle": "360 deg", "name": "Rev", "body_name": "Shaft"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0.0, 2.095, 0.0]], "radius": 1.8, "name": "F1", "turn": "mitre"}));
    let before = valid_volume(&mut s, "Shaft");
    run(&mut s, "solid.fillet", json!({"edges": [[0.0, 4.49475, 0.0]], "radius": 0.6, "name": "F2", "turn": "mitre"}));
    let after = valid_volume(&mut s, "Shaft");
    assert!(after < before, "expected material removal: {after} < {before}");
    // Analytic Pappus volume for r_small=2.095, h_small=10, r_big=4.49475, h_big=6, r1=1.8, r2=0.6.
    assert!((after - 527.490_965_506_658).abs() < 1e-6, "volume {after}");
}

/// [T-4536](https://tickets.solidcraft.io/t/4536): a rim that is one tangent chain with a sliver
/// edge in it, as a spline rim built over a rounded one was left with an edge 0.15 µm long. Here a
/// stadium, two half circles of radius 5 joined by straight sides 0.1 µm long, extruded 10. A
/// sliver's middle, which is all an app can record for it (the Fillet dialog's tangent chain lists
/// every edge of the chain), lies within the pick's reach of both its ends, where the arcs carry on,
/// so the pick was refused as a point where 2 edges meet. A fillet or chamfer with tangent
/// propagation rounds the whole rim whichever of those edges the pick is, so it stands; without
/// propagation it is still ambiguous, and so is a variable radius, which starts from the picked edge.
#[test]
fn a_pick_on_a_sliver_edge_of_a_tangent_rim_stands_for_that_rim() {
    let side = 1e-4;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 5], "through": [-5, 0], "end": [0, -5]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -5], [side, -5]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [side, -5], "through": [5.0 + side, 0], "end": [side, 5]}));
    run(&mut s, "sketch.line", json!({"points": [[side, 5], [0, 5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Stadium"}));
    let sliver = json!([side / 2.0, 5, 10]);
    let edges = s.model.state().body("Stadium").map(|b| b.mesh().edges.iter().filter(|e| e.iter().all(|p| (p.z - 10.0).abs() < 1e-9)).count());
    assert_eq!(edges, Some(4), "the top rim is two arcs and two slivers");
    for (cmd, size) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
        let picks = super::edge_points(&s, &json!({"edges": [sliver], size: 0.5}), cmd).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert_eq!(picks.points.len(), 1, "{cmd}");
        for apart in [json!({"tangent_chain": false}), json!({"type": "variable", "radius2": 1, "start": [-5, 0, 10]})] {
            let mut p = json!({"edges": [sliver], size: 0.5});
            for (k, v) in apart.as_object().into_iter().flatten() {
                p[k] = v.clone();
            }
            let Err(e) = super::edge_points(&s, &p, cmd) else { panic!("{cmd} {apart}: the pick is taken") };
            assert!(e.to_string().contains("edges meet"), "{cmd} {apart}: {e}");
        }
    }
}

/// #33718: a hole through a ball whose rim has an arc 0.0007 long (radius 0.5) between two straight
/// sides, as a profile of many short steps has once its corners are rounded. The wall's upright
/// edges at the arc's ends join its faces tangentially, but the arc's face is too narrow for the
/// display mesh to tell, so they counted and the arc's middle was refused as a point where 4 edges
/// meet. It stands for the rim, as on a flat body; without propagation it is still ambiguous.
#[test]
fn a_pick_on_a_sliver_edge_of_a_rim_on_a_ball_stands_for_that_rim() {
    let (r, length) = (0.5_f64, 0.0007);
    let turn = length / r;
    let on_arc = |a: f64| [r * a.det_sin(), 10.0 + r - r * a.det_cos()];
    let end = on_arc(turn);
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"diameter": 60, "body_name": "Ball"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.line", json!({"points": [[-8, 10], [0, 10]], "infer": false}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, 10], "through": on_arc(turn / 2.0), "end": end}));
    let far = [end[0] + 8.0 * turn.det_cos(), end[1] + 8.0 * turn.det_sin()];
    run(&mut s, "sketch.line", json!({"points": [end, far, [0, 18], [-8, 10]], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 80, "direction": "symmetric", "operation": "cut", "targets": ["Ball"]}));
    let [x, y] = on_arc(turn / 2.0);
    let sliver = json!([x, y, (900.0 - x * x - y * y).sqrt()]);
    for (cmd, size) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
        let picks = super::edge_points(&s, &json!({"edges": [sliver], size: 0.3}), cmd).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert_eq!(picks.points.len(), 1, "{cmd}");
        let Err(e) = super::edge_points(&s, &json!({"edges": [sliver], size: 0.3, "tangent_chain": false}), cmd) else {
            panic!("{cmd} without propagation: the pick is taken")
        };
        assert!(e.to_string().contains("edges meet"), "{cmd}: {e}");
    }
    let before = valid_volume(&mut s, "Ball");
    run(&mut s, "solid.fillet", json!({"body": "Ball", "edges": [sliver], "radius": 0.3}));
    let after = valid_volume(&mut s, "Ball");
    assert!(after < before, "expected material removal: {after} < {before}");
}

/// A cylinder (radius 100, height 100) with a slanted flat, the plane y + 0.4 z = 60. The flat
/// meets the cylinder along two edges that are mirror images in the plane x = 0, and the part is
/// its own mirror image there, so a round takes the same volume off either edge. The cylinder's
/// seam, 0.6131 radians from +X, runs from the bottom rim up to the +X edge 6.9 mm from the
/// edge's lower end, and splits that edge in two there. The +X round was refused from radius 4.91
/// up as larger than its faces allow, and at every radius with the tangent chain off, because the
/// picked piece ran on into the piece past the seam (#26811).
#[test]
fn a_round_on_a_slanted_flat_s_edge_beside_the_cylinder_seam_equals_its_mirror_image() {
    let rounded = |x: f64, radius: f64, tangent_chain: bool| {
        let mut session = Session::default();
        let s = &mut session;
        run(s, "solid.cylinder", json!({"radius": 100, "height": 100, "body_name": "Part"}));
        run(s, "sketch.create", json!({"plane": "YZ", "name": "Side"}));
        run(s, "sketch.line", json!({"closed": true, "points": [[100, -100], [-20, 200], [200, 200], [200, -100]]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Side", "distance": 400, "direction": "symmetric", "operation": "cut", "targets": ["Part"]}));
        let mut fillet = json!({"body": "Part", "edges": [[x, 40, 50]], "radius": radius});
        if !tangent_chain {
            fillet["tangent_chain"] = Value::Bool(false);
        }
        run(s, "solid.fillet", fillet);
        valid_volume(s, "Part")
    };
    for radius in [4.91, 10.0] {
        let mirror = rounded(-91.652, radius, true);
        for tangent_chain in [true, false] {
            let got = rounded(91.652, radius, tangent_chain);
            assert!((got - mirror).abs() < 1e-6 * mirror, "R{radius}, tangent_chain = {tangent_chain}: {got} vs the -X edge's {mirror}");
        }
    }
}

// `super::edge_points` lists a body's edges once for all the `{body, index}` picks on it, where it
// used to list every edge of the body again for each such pick (#28211). The old function is kept
// here as the reference: the points, the body kept and the errors are the same, bit for bit and
// word for word, and the errors come at the same pick.

thread_local! {
    /// Bodies whose edges [`super::edge_points`] listed on this thread.
    pub(super) static EDGE_LISTS: Cell<usize> = const { Cell::new(0) };
    /// Bodies whose edges [`edge_points_before`] listed on this thread.
    static LISTED_BEFORE: Cell<usize> = const { Cell::new(0) };
}

/// [`super::edge_points`] before #28211, word for word but for the counter and the list's limit,
/// which follows the handler's (#35335). The refusal of a pick that several edges are as near to
/// is worded by [`tied_edges`] in both, so that its words stay the same here (#12906).
fn edge_points_before(s: &Session, p: &Value, cmd: &str) -> Result<EdgePicks> {
    let a = p.get("edges").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`edges` must be a list"))?;
    if a.is_empty() || a.len() > crate::schema::MAX_EDGE_PICKS {
        // The words of the refusal changed with #35866, the limit with #35335.
        return Err(bad(cmd, crate::schema::edge_count_message(a.len())));
    }
    let verb = match cmd {
        "solid.chamfer" => "chamfer",
        "solid.dogbone" => "relieve",
        _ => "round",
    };
    // A fillet or chamfer with tangent propagation blends each picked edge's whole tangent chain,
    // so a pick where edges of one chain meet blends the same edges whichever of them it is
    // (#24659). A variable or spline radius runs from the picked edge on a closed chain, where
    // the edge does matter.
    let chained = matches!(cmd, "solid.fillet" | "solid.chamfer")
        && bool_(p, "tangent_chain").unwrap_or(true)
        && !matches!(str_(p, "type").map(str::to_ascii_lowercase).as_deref(), Some("variable" | "spline"));
    let st = s.model.state();
    // A picked point must lie on an edge (within the distance the kernel re-finds an edge from)
    // of the body the feature names, or of any body: a pick far from every edge would round
    // whichever edge is nearest (#783).
    let given = str_(p, "body");
    let named = given.and_then(|n| st.bodies.iter().position(|b| b.name == n));
    // A pick's own body is the feature's, which keeps one.
    let agrees = |i: usize| -> Result<usize> {
        match given {
            Some(g) if named != Some(i) => {
                let n = st.bodies.get(i).map_or("", |b| b.name.as_str());
                Err(bad(cmd, format!("an edge names `{n}`, but `body` is `{g}`: give one")))
            }
            _ => Ok(i),
        }
    };
    let identity = |i: usize, b: &solidcraft_doc::ModelBody| PickRow {
        body: i,
        name: b.name.clone(),
        frame: solidcraft_doc::IDENTITY,
        inverse: solidcraft_doc::IDENTITY,
    };
    // Mesh bodies have no edges to pick: rounding one is refused later, saying why.
    let local: Vec<PickRow> = st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()).map(|(i, b)| identity(i, b)).collect();
    let placed = crate::frames::placed(s);
    // Worked out for the first pick looked up where it was picked.
    let world: std::cell::OnceCell<Vec<PickRow>> = std::cell::OnceCell::new();
    let world_rows = || {
        world.get_or_init(|| {
            let index: std::collections::BTreeMap<&str, usize> = st.bodies.iter().enumerate().map(|(i, b)| (b.definition_name(), i)).collect();
            s.body_frames()
                .iter()
                .filter_map(|(name, own, frame)| {
                    let body = *index.get(own.as_str())?;
                    let inverse = solidcraft_doc::mat_inverse(frame)?;
                    (!st.bodies.get(body)?.body.is_mesh()).then(|| PickRow { body, name: name.clone(), frame: *frame, inverse })
                })
                .collect()
        })
    };
    // Per body, worked out once.
    let mut shapes: std::collections::BTreeMap<usize, EdgeShape> = std::collections::BTreeMap::new();
    let shape_of = |i: usize, shapes: &mut std::collections::BTreeMap<usize, EdgeShape>| {
        if shapes.contains_key(&i) {
            return;
        }
        let Some(b) = st.bodies.get(i) else { return };
        let size = b.body.size();
        // Use the display mesh (chord tolerance + DISPLAY_ANGLE) that viewport picking and the
        // Fillet/Chamfer dialogs read, so small curved blends keep their interior arc points.
        let m = b.mesh();
        let shape = if !m.edges.is_empty() || !m.triangles.is_empty() {
            // The display mesh flags seams (a smooth surface meeting itself, as down the side
            // of a cylinder) and edges where faces meet tangentially, neither of which is meant
            // by a pick.
            Some((
                size,
                Vec::new(),
                m.seams.iter().zip(&m.smooth_edges).map(|(s, t)| *s || *t).chain(m.seams.iter().skip(m.smooth_edges.len()).copied()).collect(),
                Some(m),
            ))
        } else {
            let tol = (size * 2e-3).max(1e-3);
            b.body.edge_polylines(tol).ok().map(|edges| (size, edges, Vec::new(), None))
        };
        if let Some(shape) = shape {
            shapes.insert(i, shape);
        }
    };
    let mut out = Vec::new();
    // Per pick: the body it was found on, where it was picked, and how far from that body's edge.
    let mut found: Vec<(usize, String, Vec3, Vec3, f64)> = Vec::new();
    let mut seen: Vec<Vec3> = Vec::new();
    for (entry, e) in a.iter().enumerate() {
        let pt = match edge_ref_form(e).map_err(|why| bad(cmd, why))? {
            EdgeRefForm::Point(pt) => pt,
            EdgeRefForm::Index { body, index } => {
                let idx = index as usize;
                let b = st.body(body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
                let tol = (b.body.size() * 2e-3).max(1e-3);
                LISTED_BEFORE.with(|n| n.set(n.get() + 1));
                let edges = b.body.edges(tol)?;
                let mid = edges.get(idx).ok_or_else(|| bad(cmd, format!("{body} has no edge {idx}")))?.mid;
                if let Some(i) = st.bodies.iter().position(|m| m.name == b.name) {
                    found.push((agrees(i)?, b.name.clone(), mid, mid, 0.0));
                }
                out.push(mid);
                continue;
            }
        };
        // The nth pick seen at this point is the nth remembered there.
        let nth = seen.iter().filter(|q| **q == pt).count();
        seen.push(pt);
        let picked = crate::frames::picked_world(pt, nth).filter(|_| placed);
        let shown = picked.unwrap_or(pt);
        let own = match e.get("body").and_then(Value::as_str) {
            Some(n) => Some(agrees(st.bodies.iter().position(|b| b.name == n).ok_or_else(|| bad(cmd, format!("no body `{n}`")))?)?),
            None => named,
        };
        // Named: on that body only, in its frame. Else where it was picked, on every placed body;
        // a command run by another without the world point, or a design with no placement to look
        // through, sees the bodies in their own frames.
        let (w, rows): (Vec3, Vec<&PickRow>) = match (own, picked) {
            (Some(i), _) => (pt, local.iter().filter(|r| r.body == i).collect()),
            (None, Some(w)) if !world_rows().is_empty() => (w, world_rows().iter().collect()),
            _ => (pt, local.iter().collect()),
        };
        let q_of = |r: &PickRow| {
            let q = solidcraft_doc::apply_point(&r.inverse, w);
            (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
        };
        // Only bodies whose box (grown by the reach) holds the pick: an edge lies in its body's box.
        let culled: Vec<(usize, Vec3)> = rows
            .iter()
            .enumerate()
            .filter_map(|(k, r)| {
                let b = st.bodies.get(r.body)?;
                let q = q_of(r)?;
                b.outline_bounds().inflated(edge_reach(b.body.size())).contains(q).then_some((k, q))
            })
            .collect();
        for (k, _) in &culled {
            if let Some(r) = rows.get(*k) {
                shape_of(r.body, &mut shapes);
            }
        }
        let mut hits: Vec<RowHit> = Vec::new();
        for (k, q) in culled {
            let Some(r) = rows.get(k) else { continue };
            let (Some((size, listed, seams, mesh)), Some(b)) = (shapes.get(&r.body), st.bodies.get(r.body)) else { continue };
            // The display mesh's polylines, else the body's own edge list.
            let edges = mesh.as_ref().map_or(listed, |m| &m.edges);
            let chord = (size * 2e-3).max(1e-3);
            let mut near = Vec::new();
            let mut candidates = Vec::new();
            for (i, points) in edges.iter().enumerate() {
                let d = polyline_dist(points, q);
                if d <= edge_reach(*size) {
                    // Where two faces meet tangentially (a flat wall running into a round one)
                    // there is nothing to blend, so nobody means the edge by the pick (#12215).
                    // Decided only for the edges near the pick: it reads the faces' normals.
                    let seam =
                        seams.get(i).copied().unwrap_or(false) || mesh.as_ref().is_some_and(|m| m.tangent_join(i, solidcraft_geom::TANGENT_CHAIN));
                    near.push((i, d, seam, leaving(points, q)));
                    candidates.push((i, d, seam));
                }
            }
            if near.is_empty() {
                continue;
            }
            // Seams count only where nothing else is near.
            let edge_like = candidates.iter().any(|(_, _, seam)| !seam);
            let candidates: Vec<(usize, f64)> = candidates.into_iter().filter(|(_, _, seam)| !edge_like || !seam).map(|(i, d, _)| (i, d)).collect();
            let near_poly = near.iter().map(|(_, d, ..)| *d).fold(f64::INFINITY, f64::min);
            let polyline = candidates.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
            let foot_limit = if polyline.is_finite() { polyline.max(near_poly) } else { near_poly } + 2.0 * chord + 1e-3;
            let mut foots: std::collections::BTreeMap<usize, (f64, Vec3)> = std::collections::BTreeMap::new();
            for &(i, d, ..) in &near {
                if d <= foot_limit
                    && let Some(foot) = edge_foot(&b.body, i, q)
                {
                    foots.insert(i, foot);
                }
            }
            // Refine near-pick distances to the exact curves so a small or shallow curved edge
            // isn't tied with an adjacent tangent edge by chord sag.
            let near = near.into_iter().map(|(i, d, seam, dir)| (foots.get(&i).map_or(d, |(exact, _)| *exact), seam, dir, i)).collect();
            let (d, edge) = candidates
                .iter()
                .filter(|(_, d)| *d <= polyline + 2.0 * chord)
                .map(|(i, d)| (foots.get(i).map_or(*d, |(_, foot)| solidcraft_doc::apply_point(&r.frame, *foot).dist(w)), *i))
                .fold((f64::INFINITY, None), |best, (d, i)| if d < best.0 { (d, Some(i)) } else { best });
            hits.push(RowHit { row: k, q, d, edge, edge_like, near });
        }
        if hits.is_empty() {
            if rows.is_empty() {
                out.push(pt);
                continue;
            }
            // How far the nearest edge is, on every body the pick was looked up on.
            let mut nearest = f64::INFINITY;
            for r in &rows {
                let Some(q) = q_of(r) else { continue };
                shape_of(r.body, &mut shapes);
                let Some((_, listed, _, mesh)) = shapes.get(&r.body) else { continue };
                let edges = mesh.as_ref().map_or(listed, |m| &m.edges);
                nearest = edges.iter().map(|points| polyline_dist(points, q)).fold(nearest, f64::min);
            }
            let far = if nearest.is_finite() { format!("the nearest edge is {nearest:.3} mm away") } else { "there is no edge".to_string() };
            // In a long list, which entry it is (#26245): the point alone leaves it to be found.
            let which = if a.len() > 1 { format!("edge pick {} of {}: ", entry + 1, a.len()) } else { String::new() };
            return Err(bad(cmd, format!("{which}no edge at [{}, {}, {}]: {far}", shown.x, shown.y, shown.z)));
        }
        // A body with only a seam there has no edge to blend, where another body has one.
        if hits.iter().any(|h| h.edge_like) {
            hits.retain(|h| h.edge_like);
        }
        // Bodies with an edge as near as the nearest one's: the pick is on both. A pick off its
        // curve by e widens the window to about 2e. The same body placed twice, at the same
        // edge or point of its frame, is one edge.
        let d_min = hits.iter().map(|h| h.d).fold(f64::INFINITY, f64::min);
        let mut groups: Vec<&RowHit> = Vec::new();
        for h in hits.iter().filter(|h| h.d <= 2.0 * d_min + 1e-3) {
            let Some(r) = rows.get(h.row) else { continue };
            let size = shapes.get(&r.body).map_or(1.0, |(size, _, _, _)| *size);
            let same = |g: &&RowHit| {
                rows.get(g.row).is_some_and(|o| o.body == r.body) && ((g.edge.is_some() && g.edge == h.edge) || g.q.dist(h.q) <= 1e-6 * size.max(1.0))
            };
            if !groups.iter().any(same) {
                groups.push(h);
            }
        }
        if groups.len() > 1 {
            let names: Vec<String> = groups.iter().filter_map(|g| rows.get(g.row).map(|r| r.name.clone())).collect();
            let hidden: String = names.iter().filter(|n| !s.body_visible(n)).map(|n| format!(" ({n} is hidden)")).collect();
            return Err(bad(
                cmd,
                format!(
                    "[{}, {}, {}] lies on edges of {} bodies, {}: name the one to {verb} with `body`{hidden}",
                    shown.x,
                    shown.y,
                    shown.z,
                    names.len(),
                    and_list(&names, NAMED_BODIES)
                ),
            ));
        }
        let Some(hit) = hits.iter().filter(|h| h.d <= d_min).chain(hits.iter()).next() else { continue };
        let Some(row) = rows.get(hit.row) else { continue };
        // A point where several edges meet (a corner) is ambiguous: the kernel would round one of
        // them, picked silently (#5173). Edges that carry straight on through the point (the two
        // halves of a circle) are one edge to whoever picked it, and seams and tangent joins don't
        // count. Directions come from the polylines' end chords, which lean off a curve's
        // tangent: within about 45° of opposite counts as carrying on (edges at a real corner are
        // far from opposite). The pieces a seam splits one edge into are one edge, decided from
        // the exact record ([`solidcraft_doc::ModelBody::whole_edge`]): on a large body a short
        // piece is a single chord, which can lean far from the curve's tangent (#24659).
        let nearest = hit.near.iter().map(|(d, ..)| *d).fold(f64::INFINITY, f64::min);
        let mut meeting: Vec<Option<Vec3>> = Vec::new();
        let mut wholes: Vec<Vec<usize>> = Vec::new();
        for (_, _, dir, i) in hit.near.iter().filter(|(d, seam, ..)| !seam && *d <= nearest + 1e-3) {
            if wholes.iter().any(|w| w.contains(i)) {
                continue;
            }
            wholes.push(st.bodies.get(row.body).map_or_else(|| vec![*i], |b| b.whole_edge(*i)));
            meeting.push(*dir);
        }
        let mut chains = 0usize;
        while let Some(dir) = meeting.pop() {
            chains += 1;
            if let Some(dir) = dir
                && let Some(j) = meeting.iter().position(|o| o.is_some_and(|other| other.dot(dir) < -0.7))
            {
                meeting.swap_remove(j);
            }
        }
        // Edges of one tangent chain meeting there, the chain rounded whole, are one pick: as where
        // a sliver edge a fraction of a micrometre long sits in a spline rim, its middle (all an
        // app can record for it) within the pick's reach of both its ends (T-4536).
        let in_one_chain = || st.bodies.get(row.body).is_some_and(|b| one_tangent_chain(b, hit.q, &wholes.concat()));
        if chains > 1 && !(chained && in_one_chain()) {
            return Err(bad(cmd, format!("[{}, {}, {}] {}", shown.x, shown.y, shown.z, tied_edges(chains, nearest))));
        }
        found.push((row.body, row.name.clone(), hit.q, shown, hit.d));
        out.push(hit.q);
    }
    if given.is_some() {
        return Ok(EdgePicks { points: out, body: given.map(str::to_string), moved: Vec::new() });
    }
    let mut bodies: Vec<(usize, String)> = Vec::new();
    for (i, name, ..) in &found {
        if !bodies.iter().any(|(b, _)| b == i) {
            bodies.push((*i, name.clone()));
        }
    }
    let body = match bodies.as_slice() {
        // One body of several: the feature keeps it, so the model never looks the edges up on
        // another body that has one in the same place in its own frame.
        [(i, _)] => st.bodies.get(*i).filter(|_| local.len() > 1).map(|b| b.name.clone()),
        [] => None,
        _ => {
            // Several: each edge is looked up on its own when the model is built, on whichever
            // body has an edge there in its own frame, so another body's edge there is refused.
            for (i, _, q, shown, d) in &found {
                for other in local.iter().filter(|r| r.body != *i) {
                    let Some(b) = st.bodies.get(other.body) else { continue };
                    let reach = edge_reach(b.body.size());
                    if !b.outline_bounds().inflated(reach).contains(*q) {
                        continue;
                    }
                    shape_of(other.body, &mut shapes);
                    let Some((size, listed, seams, mesh)) = shapes.get(&other.body) else { continue };
                    let edges = mesh.as_ref().map_or(listed, |m| &m.edges);
                    // The exact curve is no nearer than the polyline less its chord tolerance.
                    let chord = (size * 2e-3).max(1e-3);
                    let ghost = edges.iter().enumerate().filter(|(k, _)| !seams.get(*k).copied().unwrap_or(false)).any(|(k, points)| {
                        let poly = polyline_dist(points, *q);
                        poly <= reach && poly - chord <= 2.0 * d + 1e-3 && edge_foot(&b.body, k, *q).map_or(poly, |(d, _)| d) <= 2.0 * d + 1e-3
                    });
                    if ghost {
                        let names: Vec<String> = bodies.iter().map(|(_, n)| n.clone()).collect();
                        return Err(bad(
                            cmd,
                            format!(
                                "the picks lie on {} bodies, {}, and at [{}, {}, {}] {} has an edge in the same place in its own component: {verb} each body in a command of its own, naming it with `body`",
                                names.len(),
                                and_list(&names, NAMED_BODIES),
                                shown.x,
                                shown.y,
                                shown.z,
                                b.name
                            ),
                        ));
                    }
                }
            }
            None
        }
    };
    Ok(EdgePicks { points: out, body, moved: Vec::new() })
}

/// A block with one upright edge rounded, and a cylinder apart from it.
fn two_bodies() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5]], "radius": 2}));
    run(&mut s, "solid.cylinder", json!({"base": [100, 0, 0], "radius": 5, "height": 10, "operation": "new", "body_name": "Rod"}));
    s
}

/// The points as bits and the body kept, or the error as written.
type Picked = std::result::Result<(Vec<[u64; 3]>, Option<String>), String>;

fn picked(r: Result<EdgePicks>) -> Picked {
    r.map(|p| (p.points.iter().map(|q| [q.x.to_bits(), q.y.to_bits(), q.z.to_bits()]).collect(), p.body)).map_err(|e| e.to_string())
}

/// Both versions on `p`: (bodies listed before, bodies listed now, the result). Panics unless they
/// give the same.
fn same(s: &Session, p: &Value, cmd: &str) -> (usize, usize, Picked) {
    LISTED_BEFORE.with(|n| n.set(0));
    let old = picked(edge_points_before(s, p, cmd));
    let before = LISTED_BEFORE.with(Cell::get);
    EDGE_LISTS.with(|n| n.set(0));
    let new = picked(super::edge_points(s, p, cmd));
    let after = EDGE_LISTS.with(Cell::get);
    assert_eq!(old, new, "{cmd} {p}");
    (before, after, new)
}

fn index(body: &str, index: u64) -> Value {
    json!({"body": body, "index": index})
}

fn fillet(picks: Vec<Value>) -> Value {
    json!({"edges": Value::Array(picks), "radius": 1})
}

/// Each body's edge midpoints, as the model lists them.
fn midpoints(s: &Session, body: &str) -> Vec<Vec3> {
    let st = s.model.state();
    let b = st.body(body).unwrap_or_else(|| panic!("no {body}"));
    let tol = (b.body.size() * 2e-3).max(1e-3);
    b.body.edges(tol).unwrap_or_else(|e| panic!("{body}: {e}")).into_iter().map(|e| e.mid).collect()
}

/// Fixed-seed numbers in [0, 1).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n.saturating_sub(1))
    }
}

#[test]
fn edge_index_a_body_s_edges_are_listed_once_for_all_its_index_picks() {
    let s = two_bodies();
    let picks = (0..6).map(|i| index("Block", i)).chain((0..2).map(|i| index("Rod", i))).chain([index("Block", 2)]).collect();
    let (before, after, out) = same(&s, &fillet(picks), "solid.fillet");
    let (points, body) = out.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((points.len(), body), (9, None));
    assert_eq!(points.get(2), points.get(8), "the same edge twice is the same point");
    assert_eq!((before, after), (9, 2));
}

#[test]
fn edge_index_many_picks_on_one_body_list_it_once() {
    let s = two_bodies();
    let edges = midpoints(&s, "Block").len() as u64;
    assert!(edges > 12, "the round adds edges to the block's 12: {edges}");
    let picks = (0..40).map(|i| index("Block", i % edges)).collect();
    let (before, after, out) = same(&s, &fillet(picks), "solid.chamfer");
    assert!(out.is_ok(), "{out:?}");
    assert_eq!((before, after), (40, 1));
    assert!(before >= 20 * after);
}

#[test]
fn edge_index_errors_come_at_the_same_pick() {
    let s = two_bodies();
    let cases: Vec<(Value, &str)> = vec![
        (fillet(vec![index("Ghost", 0)]), "no body `Ghost`"),
        (fillet(vec![index("Block", 0), index("Block", 999)]), "Block has no edge 999"),
        (fillet(vec![index("Block", 0), index("Block", u64::MAX)]), "has no edge"),
        (fillet(vec![index("Block", 0), json!("bad"), index("Rod", 0)]), "an edge is a point"),
        (fillet(vec![index("Block", 0), json!({"body": "Block", "index": -1})]), "edge `index` must be a number"),
        (fillet(vec![index("Block", 1), json!([500, 500, 500]), index("Block", 2)]), "edge pick 2 of 3: no edge at [500, 500, 500]"),
        (json!({"edges": [index("Block", 0), index("Rod", 0)], "radius": 1, "body": "Rod"}), "but `body` is `Rod`"),
        (json!({"edges": vec![index("Block", 0); 4097], "radius": 1}), "the selection has 4097 edges and one feature takes at most 4096"),
        (json!({"edges": [], "radius": 1}), "select 1…4096 edges"),
    ];
    for (p, says) in cases {
        let (_, _, out) = same(&s, &p, "solid.fillet");
        let Err(e) = out else { panic!("{p}: taken") };
        assert!(e.contains(says), "{p}: {e}");
    }
    // The pick that names no edge stops the command before a later body is listed.
    let (before, after, _) = same(&s, &fillet(vec![index("Block", 0), index("Block", 999), index("Rod", 0)]), "solid.fillet");
    assert_eq!((before, after), (2, 1));
}

/// #35866: the faces of a plate with many rounded slots stand for more edges than one Chamfer or
/// Fillet takes (the issue's 1368 are taken since #35335 raised the limit to 4096). The refusal names both numbers and the way out, in the
/// handler and the strict schema alike, and a list of exactly the limit is still taken.
#[test]
fn too_many_edges_name_the_count_and_the_limit() {
    let mut s = two_bodies();
    let limit = crate::schema::MAX_EDGE_PICKS;
    assert_eq!(limit, 4096);
    for cmd in ["solid.chamfer", "solid.fillet"] {
        let p = json!({"edges": vec![index("Block", 0); 5000], "radius": 1, "distance": 1});
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains("the selection has 5000 edges") && e.contains("at most 4096"), "{cmd}: {e}");
        assert!(e.contains("one face at a time"), "{cmd}: the way out: {e}");
        let strict: Vec<String> = crate::schema::issues(cmd, &p).into_iter().map(|i| i.message).collect();
        assert!(strict.iter().any(|m| m.contains("5000 edges") && m.contains("4096")), "{cmd}: {strict:?}");
        let full = json!({"edges": vec![index("Block", 0); limit], "radius": 1, "distance": 1});
        assert!(super::edge_points(&s, &full, cmd).is_ok(), "{cmd}: {limit} edges are taken");
        let over = json!({"edges": vec![index("Block", 0); limit + 1], "radius": 1, "distance": 1});
        let e = super::edge_points(&s, &over, cmd).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains("4097 edges") && e.contains("at most 4096"), "{cmd}: {e}");
        // The strict schema draws the line at the same count, with the same words.
        let about_edges =
            |p: &Value| -> Vec<String> { crate::schema::issues(cmd, p).into_iter().map(|i| i.message).filter(|m| m.contains("edges")).collect() };
        assert!(about_edges(&full).is_empty(), "{cmd}: {:?}", about_edges(&full));
        let strict = about_edges(&over);
        assert!(strict.iter().any(|m| m.contains("4097 edges") && m.contains("at most 4096")), "{cmd}: {strict:?}");
        let strict = about_edges(&json!({"edges": [], "radius": 1, "distance": 1}));
        assert!(strict.iter().any(|m| m.contains("select 1…4096 edges")), "{cmd}: {strict:?}");
    }
    // An empty list keeps its words: nothing is picked yet.
    let e = super::edge_points(&s, &json!({"edges": [], "distance": 1}), "solid.chamfer").map(|_| ()).unwrap_err().to_string();
    assert!(e.contains("select 1…4096 edges"), "{e}");
}

#[test]
fn edge_index_random_picks_give_the_same_points_body_and_errors() {
    let s = two_bodies();
    let (block, rod) = (midpoints(&s, "Block"), midpoints(&s, "Rod"));
    let mut points = [block.as_slice(), rod.as_slice()].concat();
    // A corner, where three edges meet, and a point far from every edge.
    points.extend([Vec3::new(40.0, 30.0, 10.0), Vec3::new(500.0, 500.0, 500.0)]);
    let mut rng = Lcg(28211);
    let mut taken = 0;
    for case in 0..200 {
        // Mostly picks that stand, so that points are compared too; an index one past a body's last
        // edge, and the other kinds of wrong pick, now and then.
        let count = 1 + rng.below(6);
        let picks: Vec<Value> = (0..count)
            .map(|_| match rng.below(40) {
                0 => json!("bad"),
                1 => json!({"body": "Block", "index": -1}),
                2 => index("Ghost", 0),
                3..=14 => {
                    let q = points.get(rng.below(points.len())).copied().unwrap_or_default();
                    if rng.next() < 0.5 { json!([q.x, q.y, q.z]) } else { json!({"point": [q.x, q.y, q.z]}) }
                }
                15..=29 => index("Block", rng.below(block.len() + 1) as u64),
                _ => index("Rod", rng.below(rod.len() + 1) as u64),
            })
            .collect();
        let mut p = fillet(picks);
        match rng.below(6) {
            0 => p["body"] = json!("Block"),
            1 => p["body"] = json!("Rod"),
            _ => {}
        }
        let cmd = ["solid.fillet", "solid.chamfer", "solid.dogbone"].get(rng.below(3)).copied().unwrap_or("solid.fillet");
        let (before, after, out) = same(&s, &p, cmd);
        assert!(after <= before.min(2), "case {case}: {before} {after}");
        taken += usize::from(out.is_ok());
    }
    assert!(taken > 20, "too few cases taken to compare their points: {taken}");
}

/// Concentric treads of radii 11 and 12.5, joined by the line x = 47/16.
/// The opposite-side unit-round centres are (63/16,t) and (31/16,t),
/// t = sqrt(32895)/16: their distance is exactly 2 and their rails coincide.
#[test]
fn riser_rounds_on_concentric_treads_meet_without_a_connecting_face() {
    let mut s = Session::default();
    let d = 47.0 / 16.0;
    let t = 32895.0_f64.sqrt() / 16.0;
    let lower = [d, (121.0_f64 - d * d).sqrt()];
    let upper = [d, (156.25_f64 - d * d).sqrt()];
    let a = lower[1].det_atan2(d);
    let b = upper[1].det_atan2(d);
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"CurvedStep"}));
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({
            "start":[11,0], "through":[11.0 * (a / 2.0).det_cos(), 11.0 * (a / 2.0).det_sin()], "end":lower
        }),
    );
    run(&mut s, "sketch.line", json!({"points":[lower,upper]}));
    let mid = (b + std::f64::consts::PI) / 2.0;
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({
            "start":upper, "through":[12.5 * mid.det_cos(), 12.5 * mid.det_sin()], "end":[-12.5,0]
        }),
    );
    run(&mut s, "sketch.line", json!({"points":[[-12.5,0],[11,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"CurvedStep"}));
    run(
        &mut s,
        "solid.fillet",
        json!({
            "edges":[[lower[0],lower[1],5],[upper[0],upper[1],5]], "radius":"1 mm", "tangent_chain":false
        }),
    );

    // Green's theorem on the four retained arcs, followed by the diameter (y=0):
    // 2A = 121 theta1 + (-theta1+t) + (theta2+t) + (625/4)(pi-theta2).
    // The concave round is clockwise; its signed sector is -theta1/2.
    let theta1 = t.det_atan2(63.0 / 16.0);
    let theta2 = t.det_atan2(31.0 / 16.0);
    let area = 60.0 * theta1 - (621.0 / 8.0) * theta2 + (625.0 / 8.0) * std::f64::consts::PI + t;
    let expected = 10.0 * area;
    let actual = valid_volume(&mut s, "CurvedStep");
    assert!((actual - expected).abs() <= 1e-9 * expected, "{actual} vs {expected}");
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 1);
    assert_eq!(measured["bodies"][0]["closed"], true);
    assert_eq!(measured["bodies"][0]["kernel"]["shells"], 1);

    let listed = run(&mut s, "model.faces", json!({"body":"CurvedStep"}));
    let faces = listed["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 7); // four cylinders, two end caps and the diameter plane
    assert_eq!(faces.iter().filter(|f| f["surface_type"] == "plane").count(), 3);
    let rounds: Vec<usize> = faces
        .iter()
        .filter(|f| f["surface_type"] == "cylinder" && f["cylinder"]["radius"].as_f64().is_some_and(|r| (r - 1.0).abs() <= 1e-12))
        .map(|f| f["index"].as_u64().unwrap() as usize)
        .collect();
    assert_eq!(rounds.len(), 2, "{listed}");
    // No planar riser survives; the only side plane is the closing diameter y=0.
    for face in faces.iter().filter(|f| f["surface_type"] == "plane") {
        let n = face["plane_normal"].as_array().unwrap();
        assert!(n[0].as_f64().unwrap().abs() < 1e-12, "{face}");
    }
    let state = s.model.state();
    let body = &state.body("CurvedStep").unwrap().body;
    let query = solidcraft_kernel::query::Query::of(body);
    let seams: Vec<usize> = (0..body.edge_count())
        .filter(|&edge| {
            let adjacent = query.edge_faces(edge);
            adjacent.len() == 2 && rounds.iter().all(|f| adjacent.contains(f))
        })
        .collect();
    assert_eq!(seams.len(), 1, "the two unit cylinders must share exactly one edge");
    assert!(query.edge_is_line(seams[0]));
    let interval = query.edge_interval(seams[0]).unwrap();
    let mid = query.edge_at(seams[0], (interval[0] + interval[1]) / 2.0).unwrap().0;
    assert!((mid.x - d).abs() < 1e-10 && (mid.y - t).abs() < 1e-10 && (mid.z - 5.0).abs() < 1e-10, "{mid:?}");
}

/// Both rounds stay tangent to their treads and share one edge after consuming the riser.
fn assert_consumed_riser(s: &mut Session, body_name: &str, radius: f64, seam: [f64; 3], riser_x: f64, expected: f64, face_count: usize) {
    let actual = valid_volume(s, body_name);
    assert!((actual - expected).abs() <= 1e-9 * expected, "{actual} vs {expected}");
    let measured = run(s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 1);
    assert_eq!(measured["bodies"][0]["closed"], true);
    assert_eq!(measured["bodies"][0]["kernel"]["shells"], 1);
    let listed = run(s, "model.faces", json!({"body":body_name}));
    let faces = listed["faces"].as_array().unwrap();
    assert_eq!(faces.len(), face_count, "{listed}");
    let rounds: Vec<_> = faces
        .iter()
        .filter(|f| f["surface_type"] == "cylinder" && f["cylinder"]["radius"].as_f64().is_some_and(|r| (r - radius).abs() <= 1e-12))
        .collect();
    assert_eq!(rounds.len(), 2, "{listed}");
    let centers: Vec<_> = rounds
        .iter()
        .map(|f| {
            let o = f["cylinder"]["origin"].as_array().unwrap();
            [o[0].as_f64().unwrap(), o[1].as_f64().unwrap()]
        })
        .collect();
    let dx = centers[0][0] - centers[1][0];
    let dy = centers[0][1] - centers[1][1];
    let distance = (dx * dx + dy * dy).sqrt();
    assert!((distance - 2.0 * radius).abs() <= 1e-12, "axis distance {distance}");
    for f in faces.iter().filter(|f| f["surface_type"] == "plane") {
        let n = f["plane_normal"].as_array().unwrap();
        let point = f["point"].as_array().unwrap();
        assert!(n[0].as_f64().unwrap().abs() < 0.5 || (point[0].as_f64().unwrap() - riser_x).abs() > 1e-9, "the riser survived: {f}");
    }
    let ids: Vec<_> = rounds.iter().map(|f| f["index"].as_u64().unwrap() as usize).collect();
    let state = s.model.state();
    let body = &state.body(body_name).unwrap().body;
    let query = solidcraft_kernel::query::Query::of(body);
    let seams: Vec<_> = (0..body.edge_count())
        .filter(|&e| {
            let adjacent = query.edge_faces(e);
            adjacent.len() == 2 && ids.iter().all(|f| adjacent.contains(f))
        })
        .collect();
    assert_eq!(seams.len(), 1);
    assert!(query.edge_is_line(seams[0]));
    let interval = query.edge_interval(seams[0]).unwrap();
    let p = query.edge_at(seams[0], (interval[0] + interval[1]) / 2.0).unwrap().0;
    assert!((p.x - seam[0]).abs() < 1e-9 && (p.y - seam[1]).abs() < 1e-9 && (p.z - seam[2]).abs() < 1e-9, "{p:?}");
}

#[test]
fn riser_rounds_on_radial_concentric_treads_consume_the_riser() {
    for (radius, hole) in [(0.75_f64, false), (1.0, false), (1.0, true)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY", "name":"RadialStep"}));
        let q = std::f64::consts::FRAC_1_SQRT_2;
        run(&mut s, "sketch.arc.three_point", json!({"start":[11,0], "through":[11.0*q,11.0*q], "end":[0,11]}));
        run(&mut s, "sketch.line", json!({"points":[[0,11],[0,12.5]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start":[0,12.5], "through":[-12.5*q,12.5*q], "end":[-12.5,0]}));
        run(&mut s, "sketch.line", json!({"points":[[-12.5,0],[11,0]]}));
        if hole {
            run(&mut s, "sketch.circle.center", json!({"center":[0,5],"radius":2}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"RadialStep", "profiles":[{"point":[5,5]}]}));
        // Reverse pick order as well: placement must not depend on edge order.
        let edges = if radius == 1.0 { json!([[0, 12.5, 5], [0, 11, 5]]) } else { json!([[0, 11, 5], [0, 12.5, 5]]) };
        run(&mut s, "solid.fillet", json!({"edges":edges,"radius":radius,"tangent_chain":false}));
        // Keep the release's convex centre C2=(-r,sqrt((12.5-r)^2-r^2)).
        // C1 is on its tread offset |C1|=11+r and |C1-C2|=2r.
        let a = 11.0 + radius;
        let b = 12.5 - radius;
        let c2 = [-radius, (b * b - radius * radius).sqrt()];
        let along = (a * a + b * b - 4.0 * radius * radius) / (2.0 * b);
        let across = ((a - along) * (a + along)).sqrt();
        let c1 = [(along * c2[0] + across * c2[1]) / b, (along * c2[1] - across * c2[0]) / b];
        let t = [(c1[0] + c2[0]) / 2.0, (c1[1] + c2[1]) / 2.0];
        let alpha = c1[1].det_atan2(c1[0]);
        let beta = c2[1].det_atan2(c2[0]);
        // Green's theorem: contact angles cancel; centre terms sum to C1 cross C2.
        let cross = c1[0] * c2[1] - c1[1] * c2[0];
        let area = ((121.0 - radius * radius) * alpha + (radius * radius - 156.25) * beta + 156.25 * std::f64::consts::PI + cross) / 2.0;
        let hole_volume = if hole { 40.0 * std::f64::consts::PI } else { 0.0 };
        assert_consumed_riser(&mut s, "RadialStep", radius, [t[0], t[1], 5.0], 0.0, area * 10.0 - hole_volume, if hole { 8 } else { 7 });
        if radius == 1.0 {
            assert_fixed_convex_contact_angles(&mut s);
        }
    }
}

/// Angles are read from the actual shared tread/blend edges and blend/blend
/// edge, not inferred solely from their cylindrical surface centres.
fn assert_fixed_convex_contact_angles(s: &mut Session) {
    let listed = run(s, "model.faces", json!({"body":"RadialStep"}));
    let faces = listed["faces"].as_array().unwrap();
    let cylinders = |radius: f64| -> Vec<usize> {
        faces
            .iter()
            .filter(|f| f["surface_type"] == "cylinder" && f["cylinder"]["radius"].as_f64().is_some_and(|r| (r - radius).abs() <= 1e-12))
            .map(|f| f["index"].as_u64().unwrap() as usize)
            .collect()
    };
    let rounds = cylinders(1.0);
    let lower = cylinders(11.0);
    let upper = cylinders(12.5);
    assert_eq!(rounds.len(), 2);
    assert_eq!(lower.len(), 1);
    assert_eq!(upper.len(), 1);
    let state = s.model.state();
    let body = &state.body("RadialStep").unwrap().body;
    let query = solidcraft_kernel::query::Query::of(body);
    let angle_between = |a: &[usize], b: &[usize]| {
        let edges: Vec<_> = (0..body.edge_count())
            .filter(|&e| {
                let on = query.edge_faces(e);
                on.len() == 2 && a.iter().any(|f| on.contains(f)) && b.iter().any(|f| on.contains(f))
            })
            .collect();
        assert_eq!(edges.len(), 1);
        assert!(query.edge_is_line(edges[0]));
        let iv = query.edge_interval(edges[0]).unwrap();
        let p = query.edge_at(edges[0], (iv[0] + iv[1]) / 2.0).unwrap().0;
        -p.x.det_atan2(p.y) * 180.0 / std::f64::consts::PI
    };
    for (actual, expected) in [
        (angle_between(&lower, &rounds), -4.467114391),
        (angle_between(&upper, &rounds), 4.988541976),
        (angle_between(&rounds[..1], &rounds[1..]), 0.159892876),
    ] {
        assert!((actual - expected).abs() <= 1e-9, "contact angle {actual} vs {expected} degrees");
    }
}

/// Release placement: the convex centre stays at (11,3.5), the concave
/// centre is (11+sqrt(15)/2,4), and their midpoint is (11+sqrt(15)/4,3.75).
/// Relative to the symmetric S the boundary shifts left by delta=1-sqrt(15)/4,
/// subtracting 1.5*delta from its area. This pins 0.69.0's 779.523687548 mm³.
#[test]
fn riser_rounds_on_planar_treads_consume_the_riser() {
    for radius in [0.75_f64, 1.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Step"}));
        run(&mut s, "sketch.line", json!({"points":[[0,0],[20,0],[20,3],[12,3],[12,4.5],[0,4.5]],"closed":true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"Step"}));
        run(&mut s, "solid.fillet", json!({"edges":[[12,3,5],[12,4.5,5]],"radius":radius,"tangent_chain":false}));
        let h = 1.5;
        let offset = radius - h / 2.0;
        let w = (radius * radius - offset * offset).sqrt();
        let delta = radius - w;
        let expected = (78.0 - h * delta) * 10.0;
        assert_consumed_riser(&mut s, "Step", radius, [12.0 - delta, 3.75, 5.0], 12.0, expected, 9);
    }
}

/// 0.69.0 refuses this step: a 0.5 mm riser below a tread that spans x = 11.03 to 12.
/// The pair keeps the concave centre at (13,4). Its partner is at height 2.5 and 2 mm away, at
/// (13-sqrt(7)/2,2.5), so the pair's tread contact x = 11.677 lies on that tread.
#[test]
fn riser_rounds_on_a_narrow_tread_build_after_the_ordinary_path_refuses() {
    let (left, h) = (11.03, 0.5);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Step"}));
    run(&mut s, "sketch.line", json!({"points":[[left,0],[20,0],[20,3],[12,3],[12,3.0 + h],[left,3.0 + h]],"closed":true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"Step"}));
    run(&mut s, "solid.fillet", json!({"edges":[[12,3,5],[12,3.0 + h,5]],"radius":1.0,"tangent_chain":false}));
    // The two arcs are point-symmetric about their shared edge, so they bound the same area as
    // a straight riser through it, delta to the right of the original one.
    let delta = 1.0 - 7.0_f64.sqrt() / 4.0;
    let area = 3.0 * (20.0 - left) + h * (12.0 - left) + h * delta;
    assert_consumed_riser(&mut s, "Step", 1.0, [12.0 + delta, 3.0 + h / 2.0, 5.0], 12.0, area * 10.0, 9);
}

/// The step of the test above with `fit: reduce`, saved by 0.69.0 with rounds of 0.25 mm. Two equal
/// rounds that fit on a square riser take and add the same area, so the section keeps the
/// unrounded 3 x 8.97 + 0.5 x 0.97 = 27.395 mm². The design opens as it was, and the
/// same step made now is the same, with the note that the radius is reduced.
#[test]
fn riser_rounds_reduced_by_0_69_0_stay_reduced() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/riser-rounds-reduced-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let reduced = |s: &mut Session, when: &str| {
        let volume = valid_volume(s, "Step");
        assert!((volume - 273.95).abs() <= 1e-9 * 273.95, "{when}: {volume}");
        let listed = run(s, "model.faces", json!({"body":"Step"}));
        let radii: Vec<_> = listed["faces"].as_array().unwrap().iter().filter_map(|f| f["cylinder"]["radius"].as_f64()).collect();
        assert_eq!(radii.len(), 2, "{when}: {listed}");
        assert!(radii.iter().all(|r| (r - 0.25).abs() < 1e-3), "{when}: {radii:?}");
    };
    reduced(&mut s, "opened");

    // the same step made now
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"Step"}));
    run(&mut s, "sketch.line", json!({"points":[[11.03,0],[20,0],[20,3],[12,3],[12,3.5],[11.03,3.5]],"closed":true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 mm", "body_name":"Step"}));
    run(&mut s, "solid.fillet", json!({"edges":[[12,3,5],[12,3.5,5]],"radius":1.0,"fit":"reduce","tangent_chain":false}));
    reduced(&mut s, "made now");
    assert!(s.model.results.iter().any(|r| r.warning.as_ref().is_some_and(|w| w.contains("reduced"))), "{:?}", s.model.results);
}

#[test]
#[ignore = "bench: prints the bodies whose edges were listed before and after"]
fn bench_fillet_edge_index_counts() {
    let s = two_bodies();
    let edges = midpoints(&s, "Block").len() as u64;
    let scenarios: Vec<(&str, Vec<Value>)> = vec![
        ("8 edges of one body", (0..8).map(|i| index("Block", i)).collect()),
        ("every edge of one body", (0..edges).map(|i| index("Block", i)).collect()),
        ("100 picks on one body", (0..100).map(|i| index("Block", i % edges)).collect()),
        ("1000 picks on one body", (0..1000).map(|i| index("Block", i % edges)).collect()),
        ("50 picks on each of two bodies", (0..100).map(|i| if i % 2 == 0 { index("Block", i % edges) } else { index("Rod", i % 2) }).collect()),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (what, picks) in scenarios {
        let (before, after, out) = same(&s, &fillet(picks), "solid.fillet");
        assert!(out.is_ok(), "{what}: {out:?}");
        println!("| {what}: bodies' edges listed | {before} | {after} | {:.1}x |", before as f64 / after.max(1) as f64);
    }
}

/// Two R5 rounds meet halfway along a 10 mm step. Drafting the entire tangent
/// chain must certify the neighbouring cones, including their cap corners.
#[test]
fn opposite_curvature_tangent_rounds_draft_as_one_chain() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":30,"width":10,"height":10}));
    run(&mut s, "solid.box", json!({"length":15,"width":10,"height":10,"corner":[15,10,0],"operation":"join"}));
    run(&mut s, "solid.fillet", json!({"edges":[[15,10,5]],"radius":5}));
    run(&mut s, "solid.fillet", json!({"edges":[[15,20,5]],"radius":5}));
    run(
        &mut s,
        "solid.draft",
        json!({
            "faces":[[5,10,5],[13.5355,11.4645,5],[16.4645,18.5355,5],[25,20,5]],
            "angle":"1 deg", "neutral":"XY"
        }),
    );
    let measured = run(&mut s, "inspect.measure", json!({"summary":true}));
    assert_eq!(measured["body_count"], 1, "{measured}");
    // Before the draft the body is 4500 mm³: the concave R5 round adds
    // (1 - π/4)·25·10 and the convex one takes the same away. The drafted chain
    // is 10 + 2·(π/2)·5 + 10 mm long, and each wall moves z·tan(1°) at height z.
    // Positive draft about XY tilts the outward normal towards +Z: on the
    // flat walls y = y₀ - z·tan(1°), so the body loses volume. The loss is
    // the chain length times
    // ∫₀¹⁰ z·tan(1°) dz = 50·tan(1°), to first order. The rounds' second-order
    // terms, ±(π/4)·tan²(1°)·1000/3 each, stay below 0.08 mm³.
    let volume = measured["bodies"][0]["volume_mm3"].as_f64().unwrap_or(f64::NAN);
    let chain = 20.0 + 5.0 * std::f64::consts::PI;
    let first_order = chain * 50.0 * 1f64.to_radians().det_tan();
    assert!((volume - 4500.0 + first_order).abs() < 0.2, "volume {volume}, expected 4500 - {first_order}");
}

/// #29970: the command-built bore rim coincides with the round's entire inner rail.
/// The axial section integral removes 100.53881526421513 from 15278.4*pi.
#[test]
fn cone_rim_round_lands_on_bore_rim() {
    for foot_order in [0, 1, 2] {
        for diameter in [24.4, 20.0, 24.39, 24.4001, 24.41] {
            if foot_order != 0 && ![24.39, 24.4, 24.41].contains(&diameter) {
                continue;
            }
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"radius":40.0,"height":8.0,"base":[0.0,0.0,0.0],"axis":[0,0,1],"operation":"new","body_name":"A"}));
            run(
                &mut s,
                "solid.cone",
                json!({"radius":20.0,"top_radius":14.6,"height":24.0,"base":[0.0,0.0,8.0],"axis":[0,0,1],"operation":"join","targets":["A"]}),
            );
            run(
                &mut s,
                "solid.hole",
                json!({"position":[0.0,0.0,32.0],"direction":[0.0,0.0,-1.0],"diameter":diameter,"targets":["A"],"type":"simple"}),
            );
            let foot = json!({"edges":[[12.0,16.0,8.0]],"radius":4.0,"body":"A"});
            if foot_order == 1 {
                run(&mut s, "solid.fillet", foot.clone());
            }
            run(&mut s, "solid.fillet", json!({"edges":[[8.76,11.68,32.0]],"radius":3.0,"body":"A"}));
            if foot_order == 2 {
                run(&mut s, "solid.fillet", foot);
            }
            let measured = run(&mut s, "inspect.measure", json!({}));
            assert_eq!(measured["body_count"], 1);
            assert_eq!(s.model.state().body("A").unwrap().body.try_record().unwrap().shells.len(), 1);
            let actual = valid_volume(&mut s, "A");
            // The disjoint foot round adds the integral of
            // pi*((23.2-sqrt(16-t²))²-(19.1-0.225*t)²), t=-4..-36/41.
            let foot_added = if foot_order == 0 { 0.0 } else { 258.666374826613 };
            let expected = 47897.97038334205 + foot_added - std::f64::consts::PI * 32.0 * ((diameter / 2.0).det_powi(2) - 12.2_f64.det_powi(2));
            eprintln!("diameter={diameter}, foot_order={foot_order}: volume={actual}");
            assert!((actual - expected).abs() / expected < 1e-9, "{diameter}: {actual}");
        }
    }
}

/// Replay #29970, including both orders of the boss's top and foot rounds.
#[test]
fn issue29970_command_rounds_in_reversed_foot_order() {
    // +Z is the issue's exact command construction. Also build down -Z, with
    // the bore drilled up +Z, to exercise the opposite axial orientation.
    for axis in [1.0, -1.0] {
        for foot_order in [0, 1, 2] {
            let mut s = Session::default();
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius":40.0,"height":8.0,"base":[0.0,0.0,0.0],"axis":[0,0,axis],"operation":"new","body_name":"A"}),
            );
            run(
                &mut s,
                "solid.cone",
                json!({"radius":20.0,"top_radius":14.6,"height":24.0,"base":[0.0,0.0,8.0*axis],"axis":[0,0,axis],"operation":"join","targets":["A"]}),
            );
            run(
                &mut s,
                "solid.hole",
                json!({"position":[0.0,0.0,32.0*axis],"direction":[0.0,0.0,-axis],"diameter":24.4,"targets":["A"],"type":"simple"}),
            );
            let foot = json!({"edges":[[12.0,16.0,8.0*axis]],"radius":4.0,"body":"A"});
            if foot_order == 1 {
                run(&mut s, "solid.fillet", foot.clone());
            }
            run(&mut s, "solid.fillet", json!({"edges":[[8.76,11.68,32.0*axis]],"radius":3.0,"body":"A"}));
            if foot_order == 2 {
                run(&mut s, "solid.fillet", foot);
            }
            let measured = run(&mut s, "inspect.measure", json!({"bodies":["A"]}));
            assert_eq!(measured["body_count"], 1, "axis={axis}, foot_order={foot_order}");
            assert_eq!(measured["bodies"][0]["closed"], true, "axis={axis}, foot_order={foot_order}");
            assert_eq!(s.model.state().body("A").unwrap().body.try_record().unwrap().shells.len(), 1);
            let actual = valid_volume(&mut s, "A");
            // Before rounding: pi*(40²*8 + 24*(20²+20*14.6+14.6²)/3
            // - 12.2²*32) = 15278.4*pi. The top rolling circle has centre
            // (r,z)=(12.2,29) and radius 3. With t=z-29 it removes
            // integral(pi*((15.275-0.225*t)²-(12.2+sqrt(9-t²))²),
            // t=27/41..3) = 100.53881526421513 mm³.
            // The foot circle has centre (23.2,12), radius 4, and adds
            // integral(pi*((23.2-sqrt(16-t²))²-(19.1-0.225*t)²),
            // t=-4..-36/41) = 258.666374826613 mm³. The two rounds have
            // disjoint axial supports, so reversing their order preserves V.
            // Reversing the axis also preserves these section integrals.
            let expected = 15278.4 * std::f64::consts::PI - 100.53881526421513 + if foot_order == 0 { 0.0 } else { 258.666374826613 };
            assert!((actual - expected).abs() / expected < 1e-9, "axis={axis}, foot_order={foot_order}: {actual} versus {expected}");
        }
    }
}

/// A 0.5 mm round with the tangent chain on, on the rim where a flat cut meets a revolved collar
/// whose outside steps out through a concave arc, a 30° cone line and a convex arc. The cut's
/// slanted flat runs all but parallel to the cone line, so the chain runs over all three faces;
/// the round was refused with "Fillet Surface Computation Failure" (status 1001) (#28718). The
/// chain rounds the picked edge and the edges tangent to it, so it takes off more than the picked
/// edge alone, and the same cut on the far side of the axis, the mirror image across x = 0 with
/// no revolve seam in it, takes off the same.
#[test]
fn a_collar_cut_all_but_parallel_to_its_cone_step_is_rounded_along_the_tangent_chain() {
    let removed = |side: f64, tangent_chain: bool| {
        let mut session = Session::default();
        let s = &mut session;
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Collar"}));
        run(s, "sketch.line", json!({"points": [[7, 0], [9.5, 0], [9.5, 5.0]], "closed": false}));
        run(s, "sketch.arc.three_point", json!({"start": [9.5, 5.0], "end": [9.700962, 5.75], "through": [9.551111, 5.388229]}));
        run(s, "sketch.line", json!({"points": [[9.700962, 5.75], [10.799038, 7.651924]], "closed": false}));
        run(s, "sketch.arc.three_point", json!({"start": [10.799038, 7.651924], "end": [11, 8.401924], "through": [10.948889, 8.013695]}));
        run(s, "sketch.line", json!({"points": [[11, 8.401924], [11, 30], [7, 30], [7, 0]], "closed": false}));
        run(s, "sketch.finish", json!({}));
        run(
            s,
            "solid.revolve",
            json!({"sketch": "Collar", "axis": "y", "angle": "360 deg", "operation": "new", "body_name": "Collar", "profiles": [{"point": [8, 20]}]}),
        );
        run(s, "sketch.create", json!({"plane": "XZ", "name": "Flat"}));
        run(
            s,
            "sketch.line",
            json!({"points": [[side * 9.0, -1], [side * 11.0, -1], [side * 11.0, 8.633975], [side * 9.334936, 5.75]], "closed": false}),
        );
        run(s, "sketch.arc.three_point", json!({"start": [side * 9.334936, 5.75], "end": [side * 9.0, 4.5], "through": [side * 9.085185, 5.147048]}));
        run(s, "sketch.line", json!({"points": [[side * 9.0, 4.5], [side * 9.0, -1]], "closed": false}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Flat", "through_all": true, "direction": "symmetric", "operation": "cut", "targets": ["Collar"]}));
        let before = valid_volume(s, "Collar");
        let mut fillet = json!({"body": "Collar", "edges": [[side * 9.0, 3.041381, -2]], "radius": "0.5 mm"});
        if !tangent_chain {
            fillet["tangent_chain"] = Value::Bool(false);
        }
        run(s, "solid.fillet", fillet);
        before - valid_volume(s, "Collar")
    };
    let chain = removed(1.0, true);
    let picked = removed(1.0, false);
    assert!(picked > 0.0 && chain > picked, "the chain took off {chain}, the picked edge alone {picked}");
    let mirror = removed(-1.0, true);
    assert!((chain - mirror).abs() < 1e-7, "{chain} vs the mirror image's {mirror}");
}

/// Refs #2296: the reported small and large corner arcs can be rounded together.
/// This reproduces the known portion of the outline, not the missing original design.
#[test]
fn mixed_radius_arc_loop_accepts_a_command_fillet() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[16, 23], [0, 23], [0, 0], [25, 0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [25, 0], "end": [26, 1], "through": [25.70710678118655, 0.2928932188134501]}));
    run(&mut s, "sketch.line", json!({"points": [[26, 1], [26, 13]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [26, 13], "end": [16, 23], "through": [23.071067811865476, 20.071067811865472]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "body_name": "B"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[12.5, 0, 30], [25.70710678118655, 0.2928932188134501, 30], [26, 7, 30], [23.071067811865476, 20.071067811865472, 30], [8, 23, 30], [0, 11.5, 30]], "radius": "1"}),
    );
    // The outline is a 26 × 23 rectangle with radius-1 and radius-10 corners.
    // The removed round section has area a and centroid depth c. Pappus gives
    // a times the straight length plus the arc lengths at their centroid radii;
    // four edge ends at the two sharp corners each subtract a*c.
    let pi = std::f64::consts::PI;
    let a = 1.0 - pi / 4.0;
    let c = (10.0 - 3.0 * pi) / (12.0 - 3.0 * pi);
    let expected = 30.0 * (26.0 * 23.0 - 101.0 * a) - a * (76.0 + pi / 2.0 * (11.0 - 2.0 * c) - 4.0 * c);
    let actual = valid_volume(&mut s, "B");
    assert!((actual - expected).abs() < 1e-5, "{actual} versus {expected}");
    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["B"]}));
    assert_eq!(measured["bodies"][0]["closed"], true);
}

/// What a ring's step has cut down into it before the round (#20515).
#[derive(Clone, Copy)]
enum StepPocket {
    None,
    Circle(f64),
    Arch,
}

/// A ring about Z (bore r 5, outer r 12, z from -20 up to the cone r + z = 6) turned from a sketch
/// on YZ, a step cut down to the cone r + z = 2 beyond the plane x = 2, and a pocket at (0, 11)
/// cut down to the cone r + z = -2.5, all as the CLI scripts of #20515 build it; then the
/// round of `radius` on the edge where the step's wall meets its floor, ending on the pocket's
/// wall. Turning the sketch on YZ puts the seam through the pocket, splitting its floor in two.
fn ring_step_round(pocket: StepPocket, radius: &str) -> Session {
    let mut s = Session::default();
    let turn = |s: &mut Session, name: &str, points: Value| {
        run(s, "sketch.create", json!({"plane": "YZ", "name": name}));
        run(s, "sketch.line", json!({"points": points, "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.revolve", json!({"sketch": name, "axis": "Z", "angle": "360 deg", "operation": "new", "body_name": name, "name": name}));
    };
    turn(&mut s, "Disc", json!([[5, 0], [5, -20], [12, -20], [12, -6], [6, 0]]));
    // the step: beyond x = 2 within r 13, above r + z = 2
    let y = 165.0_f64.sqrt();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Step"}));
    run(&mut s, "sketch.line", json!({"points": [[2, -y], [2, y]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [2, -y], "end": [2, y], "through": [13, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Step", "distance": "30 mm", "direction": "negative", "operation": "new", "body_name": "StepTool", "name": "StepTool"}),
    );
    turn(&mut s, "StepAbove", json!([[0, 5], [40, 5], [40, -38], [0, 2]]));
    run(&mut s, "solid.combine", json!({"target": "StepTool", "tools": ["StepAbove"], "operation": "intersect"}));
    run(&mut s, "solid.combine", json!({"target": "Disc", "tools": ["StepTool"], "operation": "cut", "name": "StepCut"}));
    let outline = |s: &mut Session| match pocket {
        StepPocket::None => false,
        StepPocket::Circle(r) => {
            run(s, "sketch.circle.center", json!({"center": [0, 11], "radius": r}));
            true
        }
        StepPocket::Arch => {
            // the arch of the CLI script: a 2.5 mm crown about (0, 11) between two 2.5 mm hollows
            // about (±4.6, 9.04), closed by an arc about the axis
            for (centre, start, end) in [
                ([0.0, 0.0], [5.73373984, 11.268554066], [-5.73373984, 11.268554066]),
                ([-4.6, 9.040408206], [-2.3, 10.020204103], [-5.73373984, 11.268554066]),
                ([0.0, 11.0], [-2.3, 10.020204103], [2.3, 10.020204103]),
                ([4.6, 9.040408206], [5.73373984, 11.268554066], [2.3, 10.020204103]),
            ] {
                run(s, "sketch.arc.center_point", json!({"center": centre, "start": start, "end": end}));
            }
            true
        }
    };
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    if outline(&mut s) {
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Pocket", "distance": "30 mm", "direction": "negative", "operation": "new", "body_name": "PocketTool", "name": "PocketTool"}),
        );
        turn(&mut s, "PocketAbove", json!([[0, 5], [40, 5], [40, -42.5], [0, -2.5]]));
        run(&mut s, "solid.combine", json!({"target": "PocketTool", "tools": ["PocketAbove"], "operation": "intersect"}));
        run(&mut s, "solid.combine", json!({"target": "Disc", "tools": ["PocketTool"], "operation": "cut", "name": "PocketCut"}));
    } else {
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.fillet", json!({"edges": [[2, 6.848, -5.165]], "radius": radius, "body": "Disc", "tangent_chain": true, "name": "Round"}));
    s
}

/// #20515: a round ending on a pocket's wall, where the pocket's opening leaves no room for the
/// round's end, runs on across the pocket as if the pocket were cut after it. The expected
/// volumes are that construction made by hand (round the ring with no pocket, then cut the
/// pocket), derived and cross-checked in solidcore-ops tests/blend.rs
/// `a_round_ending_on_a_pocket_wall_runs_on_across_the_pocket`; the same commands through the
/// CLI were refused (an end overflowing the edge beside it) before.
#[test]
fn a_round_ending_on_a_pocket_wall_runs_on_across_the_pocket_through_the_commands() {
    for (pocket, radius, expected) in [
        (StepPocket::Circle(2.5), "1 mm", 5600.561134245321),
        (StepPocket::Circle(2.75), "1 mm", 5582.369631252544),
        (StepPocket::Arch, "1 mm", 5590.54245650455),
        // controls that built before: unchanged
        (StepPocket::None, "1 mm", 5719.196306276),
        (StepPocket::Circle(2.5), "0.3 mm", 5599.770285748),
        (StepPocket::Arch, "0.3 mm", 5589.769027206),
    ] {
        let mut s = ring_step_round(pocket, radius);
        let actual = valid_volume(&mut s, "Disc");
        assert!((actual - expected).abs() < 1e-5, "{radius}: {actual} versus {expected}");
        let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Disc"]}));
        assert_eq!(measured["bodies"][0]["closed"], true);
    }
}

/// #41236: rounding a boss's foot with a blind cross hole opening on `+X` only must leave the
/// `-X` side of the round whole and match fillet-first-then-hole (95790.41 mm^3 at 5 mm,
/// 96106.24 mm^3 at 6 mm, 96933.32 mm^3 at 8 mm).
#[test]
fn boss_foot_round_with_blind_cross_hole_leaves_opposite_side_whole() {
    for radius in [5.0_f64, 6.0, 8.0] {
        // Reference: fillet first, then cut the blind cross hole.
        let mut ref_s = Session::default();
        run(
            &mut ref_s,
            "solid.cylinder",
            json!({"base": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": 40, "height": 12, "operation": "new", "body_name": "Part"}),
        );
        run(
            &mut ref_s,
            "solid.cylinder",
            json!({"base": [0.0, 0.0, 12.0], "axis": [0.0, 0.0, 1.0], "radius": 20, "height": 30, "operation": "join"}),
        );
        run(&mut ref_s, "solid.fillet", json!({"edges": [[-20.0, 0.0, 12.0]], "radius": radius}));
        run(&mut ref_s, "solid.cylinder", json!({"base": [0.0, 0.0, 9.0], "axis": [1.0, 0.0, 0.0], "radius": 5.0, "height": 60, "operation": "cut"}));
        let expected = valid_volume(&mut ref_s, "Part");

        // Actual: cut the blind cross hole first, then fillet the boss's foot.
        let mut s = Session::default();
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": 40, "height": 12, "operation": "new", "body_name": "Part"}),
        );
        run(&mut s, "solid.cylinder", json!({"base": [0.0, 0.0, 12.0], "axis": [0.0, 0.0, 1.0], "radius": 20, "height": 30, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"base": [0.0, 0.0, 9.0], "axis": [1.0, 0.0, 0.0], "radius": 5.0, "height": 60, "operation": "cut"}));
        run(&mut s, "solid.fillet", json!({"edges": [[-20.0, 0.0, 12.0]], "radius": radius}));
        let actual = valid_volume(&mut s, "Part");
        assert!((actual - expected).abs() < 1e-4, "r={radius}: actual={actual} vs expected={expected}");
        let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Part"]}));
        assert_eq!(measured["bodies"][0]["closed"], true, "r={radius}");
    }
}

/// Refs #7235: adding a boss must not prevent rounding the untouched cylinder rim.
#[test]
fn cylinder_rim_round_with_a_boss_on_its_top() {
    let mut s = Session::default();
    let radius = 39.22371731491036;
    run(&mut s, "solid.cylinder", json!({"radius": radius, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-5, -5, 10], "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, radius, 10], [0, -radius, 10]], "radius": 2}));
    // Revolve the removed corner section around Z. For t in [0,r], its
    // height is r-sqrt(r*r-t*t), at distance R-r+t from the axis.
    // Integral: 2*pi*((R-r)*r*r*(1-pi/4) + r*r*r/6).
    let pi = std::f64::consts::PI;
    let r = 2.0;
    let removed = 2.0 * pi * ((radius - r) * r * r * (1.0 - pi / 4.0) + r * r * r / 6.0);
    let expected = pi * radius * radius * 10.0 + 500.0 - removed;
    let measured = volume(&mut s);
    assert!((measured - expected).abs() < 1e-4, "{measured} != {expected}");
}

#[test]
fn issue3180_redefine_captures_verified_edge_points_outside_body_box() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-50,-25],"p1":[50,25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":50,"body_name":"Block"}));
    run(&mut s, "solid.chamfer", json!({"edges":[[0,-25,50],[50,0,50],[0,25,50],[-50,0,50]],"distance":10}));
    let made = run(&mut s, "solid.fillet", json!({"edges":[[-50,0,40],[0,25,40],[50,0,40]],"radius":2}));
    let id = made["feature"].as_u64().unwrap();
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":id,"command":"solid.fillet","params":{
            "edges":[[0,-30,40],[50,0,40],[0,30,40],[-50,0,40]],"radius":"10"
        }}),
    );
    let f = s.doc.feature(id).unwrap();
    let FeatureKind::Fillet { edges, .. } = &f.kind else { panic!("fillet") };
    assert_eq!(edges.len(), 4);
    for (point, reference) in edges.iter().zip(&f.edge_refs) {
        assert!(point.0.y.abs() <= 25.0 + 1e-6);
        assert!(point.0.y >= reference.min.y - 1e-6 && point.0.y <= reference.max.y + 1e-6);
    }
    // Horizontal sections have area (100-2u)(50-2u). For the r10 round,
    // zc=40-r*tan(pi/8), u=r-sqrt(r²-(z-zc)²) over a pi/4 arc,
    // then u=z-40 up to u=10. Integrate u and u² analytically.
    let r = 10.0_f64;
    let h = r / 2.0_f64.sqrt();
    let end = r - h;
    let sector = h * h + r * r * std::f64::consts::FRAC_PI_4;
    let i1 = r * h - sector / 2.0 + (100.0 - end * end) / 2.0;
    let i2 = 2.0 * r * r * h - cad_geom::det::powi(h, 3) / 3.0 - r * sector + (1000.0 - cad_geom::det::powi(end, 3)) / 3.0;
    let expected = 100.0 * 50.0 * 50.0 - 300.0 * i1 + 4.0 * i2;
    assert!((volume(&mut s) - expected).abs() < 1e-3);
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut reopened = Session::new(crate::io::read_design(&bytes).unwrap());
    assert!((volume(&mut reopened) - expected).abs() < 1e-3);
}

#[test]
fn in_bounds_curve_picks_keep_main_points_exactly() {
    let s = two_bodies();
    let (_, _, out) = same(
        &s,
        &fillet(vec![json!([0.5857864391788871, 0.5857864360749226, 0.0]), json!({"point": [40.0, 30.0, 5.0]}), index("Block", 14)]),
        "solid.fillet",
    );
    assert!(out.is_ok(), "{out:?}");
}

/// #36093: a refusal that has to search for a size that builds makes the round several times over.
/// The first pass of a live preview, which runs at every step of a drag, leaves that to the pass once
/// the inputs stand still, with "Certify geometry" on and off: its refusal names no size. One that is
/// final but for the size says so; one the proofs may still build (5.5 mm with "Certify geometry"
/// off) is unretried, as any other. The pass the preview then runs at rest and OK name the size. The
/// slab ends in a wider drum, whose front top edge has a strip 3 mm wide to round on.
#[test]
fn a_drag_leaves_the_search_for_a_size_to_the_pass_after_it() {
    for (certify, radius, is_final) in [(true, "5.5 mm", true), (true, "6 mm", true), (false, "5.5 mm", false), (false, "6 mm", true)] {
        solidcraft_kernel::rigor::following_designs(|| {
            let case = format!("certify {certify}, {radius}");
            let mut s = Session::default();
            s.doc_mut().certify_geometry = certify;
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 3, "height": 10, "operation": "new", "body_name": "Slab"}));
            run(
                &mut s,
                "solid.cylinder",
                json!({"base": [40, 1.5, 0], "radius": 4, "height": 10, "axis": [0, 0, 1], "operation": "join", "targets": ["Slab"]}),
            );
            let fillet = json!({"edges": [[10, 0, 10]], "radius": radius});
            let cmds = [("solid.fillet".to_string(), fillet.clone())];
            let Err(first) = s.preview_world_evaluated(&cmds) else { panic!("{case}: past the strip") };
            assert_eq!((first.is_size_unsearched(), first.is_unretried()), (is_final, !is_final), "{case}: {first}");
            assert!(!first.to_string().contains("builds at"), "{case}: {first}");
            let mut rested = s.scratch();
            if is_final {
                rested.model.set_preview_at_rest(true);
            } else {
                rested.model.set_preview_certified(true);
            }
            let Err(shown) = rested.preview_world_evaluated(&cmds) else { panic!("{case}: past the strip") };
            let said = s.execute("solid.fillet", &fillet).unwrap_err().to_string();
            assert!(said.contains("it builds at a radius of 2.9"), "{case}: {said}");
            assert_eq!(shown.to_string(), said, "{case}");
            assert!(!shown.is_size_unsearched() && !shown.is_unretried(), "{case}: the pass at rest is the last");
        });
    }
}

/// As [`a_drag_leaves_the_search_for_a_size_to_the_pass_after_it`], for one fillet over two bodies,
/// each rounded on its own thread: the block takes 6 mm, the slab beside it has a strip 3 mm wide.
#[test]
fn a_drag_over_two_bodies_leaves_the_search_for_a_size_to_the_pass_after_it() {
    for certify in [true, false] {
        solidcraft_kernel::rigor::following_designs(|| {
            let mut s = Session::default();
            s.doc_mut().certify_geometry = certify;
            run(
                &mut s,
                "solid.box",
                json!({"corner": [0, 20, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "Block"}),
            );
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 3, "height": 10, "operation": "new", "body_name": "Slab"}));
            run(
                &mut s,
                "solid.cylinder",
                json!({"base": [40, 1.5, 0], "radius": 4, "height": 10, "axis": [0, 0, 1], "operation": "join", "targets": ["Slab"]}),
            );
            let fillet = json!({"edges": [[10, 20, 10], [10, 0, 10]], "radius": "6 mm"});
            let cmds = [("solid.fillet".to_string(), fillet.clone())];
            let Err(first) = s.preview_world_evaluated(&cmds) else { panic!("certify {certify}: past the strip") };
            assert!(first.is_size_unsearched(), "certify {certify}: {first}");
            assert!(!first.to_string().contains("builds at"), "certify {certify}: {first}");
            let mut rested = s.scratch();
            rested.model.set_preview_at_rest(true);
            let Err(shown) = rested.preview_world_evaluated(&cmds) else { panic!("certify {certify}: past the strip") };
            let said = s.execute("solid.fillet", &fillet).unwrap_err().to_string();
            assert!(said.contains("it builds at a radius of 2.9"), "certify {certify}: {said}");
            assert_eq!(shown.to_string(), said, "certify {certify}");
            assert!(!shown.is_size_unsearched() && !shown.is_unretried(), "certify {certify}: the pass at rest is the last");
        });
    }
}

/// #29568: with "Certify geometry" off, a fillet whose fast preview fails in a way the certified
/// run builds reports an unretried refusal (`EngineError::is_unretried`), while a settled refusal
/// (too large) does not. The certified preview pass builds the same round OK builds (adding about
/// `(1 - pi/4) * 1^2 * 198 ≈ 42.5 mm^3` along the inside floor loop) and hands its unchecked build
/// to OK.
#[test]
fn fillet_preview_retries_certified_after_unretried_fast_refusal() {
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        assert!(!s.doc.certify_geometry, "default design has Certify geometry off");
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(
            &mut s,
            "sketch.spline.fit_point",
            json!({
                "periodic": true,
                "points": [[-9.5, 23.5], [17.5, 34.0], [39.5, 11.0], [51.0, 4.0], [52.0, -7.0], [-5.0, -25.0], [3.5, -8.5], [-5.0, 12.5]]
            }),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 20}));
        run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [[17.37, 1.27, 20]], "thickness": "2 mm"}));
        let before_vol = valid_volume(&mut s, "Body1");

        let edge = [38.655569946935735, -18.957436919846305, 2.0];
        let fillet_params = json!({"body": "Body1", "edges": [edge], "radius": "1 mm"});
        let cmds = vec![("solid.fillet".to_string(), fillet_params.clone())];

        // Fast preview fails with an unretried refusal (not a settled refusal).
        let fast = s.preview_world_evaluated(&cmds);
        match fast {
            Err(ref e) => assert!(e.is_unretried(), "fast preview refusal must be marked unretried: {e}"),
            Ok(_) => {
                // If the kernel fast pass ever learns to build this round directly, still verify
                // the certified pass and OK match it cleanly.
            }
        }

        // A settled refusal (radius far too large for the 2 mm wall) is not marked unretried.
        let huge_params = json!({"body": "Body1", "edges": [edge], "radius": "50 mm"});
        let huge = vec![("solid.fillet".to_string(), huge_params.clone())];
        let Err(huge_err) = s.preview_world_evaluated(&huge) else { panic!("50 mm fillet must fail") };
        assert!(!huge_err.is_unretried(), "a settled TooLarge refusal must not trigger certified retry: {huge_err}");
        // The pass at rest, which searches for a size it can name, says what OK says.
        let mut rested = s.scratch();
        rested.model.set_preview_at_rest(true);
        let Err(shown) = rested.preview_world_evaluated(&huge) else { panic!("50 mm fillet must fail") };
        assert_eq!(shown.to_string(), s.execute("solid.fillet", &huge_params).unwrap_err().to_string());

        // Certified preview builds the exact round and records an unchecked build for OK.
        let mut scratch = s.scratch();
        scratch.model.set_preview_certified(true);
        let (preview, evaluated) = scratch.preview_world_evaluated(&cmds).expect("certified preview must build the 1 mm fillet");
        let preview_body = preview.after.body("Body1").expect("preview keeps Body1");
        let preview_measure = solidcraft_kernel::measure(&preview_body.body).expect("measure preview");
        assert_eq!(preview_body.body.face_count(), 6, "preview adds the fillet face");
        let preview_added = preview_measure.volume - before_vol;
        assert!(preview_added > 40.0 && preview_added < 45.0, "expected ~42.5 mm^3 added, got {preview_added}");

        // OK primed with the certified preview's evaluation builds the exact same valid body.
        s.prime_also(&evaluated);
        run(&mut s, "solid.fillet", fillet_params);
        let ok_vol = valid_volume(&mut s, "Body1");
        assert!((ok_vol - preview_measure.volume).abs() < 1e-4, "OK {ok_vol} vs preview {}", preview_measure.volume);
    });
}

/// The rail and sleeve of #22150, its 4 mm rounds made after the through holes or before them.
fn drilled_rail(holes_first: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":120,"width":14,"height":16,"corner":[0,38,-8],"body_name":"Rail"}));
    run(&mut s, "solid.cylinder", json!({"radius":40,"height":18,"base":[60,0,0],"axis":"X","operation":"join","targets":["Rail"]}));
    run(&mut s, "solid.cylinder", json!({"radius":32,"height":22,"base":[58,0,0],"axis":"X","operation":"cut","targets":["Rail"]}));
    let holes = |s: &mut Session| {
        for x in [8, 28, 96, 112] {
            run(s, "solid.cylinder", json!({"radius":4,"height":20,"base":[x,45,-10],"axis":"Z","operation":"cut","targets":["Rail"]}));
        }
    };
    if holes_first {
        holes(&mut s);
    }
    run(
        &mut s,
        "solid.fillet",
        json!({"body":"Rail","radius":4,"type":"constant","corner":"rolling","tangent_chain":true,"edges":[[60,52,-8],[60,52,8],[40,38,-8],[90,38,-8],[40,38,8]]}),
    );
    if !holes_first {
        holes(&mut s);
    }
    s
}

/// #41234: the upright edge of a square hole ends where two equal foot chamfers meet.
/// The round adds the square less a quarter-disc, A = r²(1 - pi/4), at its top. Both chamfer
/// faces run on under it, so its foot is at z = c + min(s1, s2), where s1 and s2 are the
/// distances into the hole from its walls. The moment of min(s1, s2) over that section is
/// m = r³(1/3 + sqrt(2)/3 - pi/4), so the added volume is (4 - c)A - m. In either pick order
/// the round is the one new face, and each chamfer keeps its name.
#[test]
fn an_inside_corner_round_ends_on_both_foot_chamfers_in_either_pick_order() {
    fn chamfer_names(s: &mut Session, chamfer: f64) -> (usize, [String; 2]) {
        let state = s.model.state();
        let model_body = state.body("Block").unwrap();
        let names = solidcraft_doc::naming::face_names(model_body);
        let name_at = |point| names[model_body.body.face_at_point(point).unwrap().unwrap()].clone();
        let at = 6.0 + chamfer / 2.0;
        let chamfers = [name_at(Vec3::new(at, 0.0, chamfer / 2.0)), name_at(Vec3::new(0.0, at, chamfer / 2.0))];
        (names.len(), chamfers)
    }

    fn check(s: &mut Session, before: f64, old: &(usize, [String; 2]), chamfer: f64, radius: f64) {
        let (faces, names) = chamfer_names(s, chamfer);
        assert_eq!(faces, old.0 + 1, "the round is the one new face");
        assert_eq!(names, old.1, "the chamfers keep their names");
        let section = radius * radius * (1.0 - std::f64::consts::FRAC_PI_4);
        let moment = radius * radius * radius * ((1.0 + std::f64::consts::SQRT_2) / 3.0 - std::f64::consts::FRAC_PI_4);
        let expected = (4.0 - chamfer) * section - moment;
        let added = volume(s) - before;
        assert!((added - expected).abs() < 1e-6, "c {chamfer}, r {radius}: added {added}, expected {expected}");
        let state = s.model.state();
        let body = &state.body("Block").unwrap().body;
        let area_at = |point| {
            let face = body.face_at_point(point).unwrap().unwrap();
            body.face_area(face).unwrap().unwrap()
        };
        let first = area_at(Vec3::new(6.0 + chamfer / 2.0, 0.0, chamfer / 2.0));
        let second = area_at(Vec3::new(0.0, 6.0 + chamfer / 2.0, chamfer / 2.0));
        assert!((first - second).abs() < 1e-6, "both chamfers have equal area: {first}, {second}");
        // The top end remains the original square-hole section with its corner filled.
        let top = area_at(Vec3::new(8.0, 8.0, 4.0));
        assert!((top - (400.0 - 144.0 + section)).abs() < 1e-6, "top {top}");
    }

    for (chamfer, radius) in [(0.5, 2.0), (1.0, 1.0)] {
        for reverse in [false, true] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 4, "body_name": "Block"}));
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-6, -6, -1], "length": 12, "width": 12, "height": 6, "operation": "cut", "targets": ["Block"]}),
            );
            let mut edges = [[6, 0, 0], [0, 6, 0]];
            if reverse {
                edges.reverse();
            }
            run(&mut s, "solid.chamfer", json!({"edges": edges, "distance": chamfer, "tangent_chain": false}));
            let before = volume(&mut s);
            let old = chamfer_names(&mut s, chamfer);
            run(&mut s, "solid.fillet", json!({"edges": [[6, 6, 2]], "radius": radius, "tangent_chain": false}));
            check(&mut s, before, &old, chamfer, radius);
            run(&mut s, "edit.undo", json!({}));
            assert!((volume(&mut s) - before).abs() < 1e-6);
            run(&mut s, "edit.redo", json!({}));
            check(&mut s, before, &old, chamfer, radius);
            let bytes = crate::io::write_design_container(&s.doc).unwrap();
            let mut reopened = Session::new(crate::io::read_design(&bytes).unwrap());
            check(&mut reopened, before, &old, chamfer, radius);
        }
    }
}

/// `rounded-chamfered-inside-corner-0.73.0.sc` was saved by the released SolidCraft 0.73.0: the
/// ring of [`an_inside_corner_round_ends_on_both_foot_chamfers_in_either_pick_order`], chamfered
/// 0.5 and rounded 2. That release carried one chamfer face on under the round and left a notch
/// over it. Opened now, the design is shown as saved at first, the rebuild says the ring came out
/// differently, and Undo shows it with both chamfers run on: the chamfered ring and
/// `3.5 A - 8 (1/3 + sqrt(2)/3 - pi/4)`, `A = 4 - pi`.
#[test]
fn a_round_over_two_foot_chamfers_saved_by_0_73_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rounded-chamfered-inside-corner-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = valid_volume(&mut s, "Ring");
    assert!((saved - 1_023.579_277_686).abs() < 1e-6, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Ring came out differently"), "{said}");
    let kept = valid_volume(&mut s, "Ring");
    assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    let quarter = std::f64::consts::FRAC_PI_4;
    let round = 14.0 * (1.0 - quarter) - 8.0 * ((1.0 + std::f64::consts::SQRT_2) / 3.0 - quarter);
    let rebuilt = valid_volume(&mut s, "Ring");
    assert!((rebuilt - (1_020.958_333_333 + round)).abs() < 1e-6, "rebuilt: {rebuilt}");
}

/// Cutting a hole and removing a round's swept volume commute: both results are
/// the rail-and-sleeve solid minus the same union of cutting volumes. In particular,
/// holes crossing a contact trace do not reduce the requested R4 to the 3 mm land.
#[test]
fn narrow_shoulder_round_commutes_with_through_holes() {
    let mut reference = drilled_rail(false);
    let expected_volume = valid_volume(&mut reference, "Rail");
    let expected = run(&mut reference, "inspect.measure", json!({"bodies":["Rail"]}));
    assert_eq!(expected["body_count"], 1);
    assert_eq!(expected["bodies"][0]["closed"], true);
    let mut actual = drilled_rail(true);
    assert!((valid_volume(&mut actual, "Rail") - expected_volume).abs() < 1e-5);
    let measured = run(&mut actual, "inspect.measure", json!({"bodies":["Rail"]}));
    assert_eq!(measured["body_count"], 1);
    assert_eq!(measured["bodies"][0]["closed"], true);
    // The sleeve retains radial extrema y,z = ±40; the rail retains
    // x = 0,120 and the middle of its outer face y = 38 + 14.
    // All these extrema lie outside the removed volumes.
    for (key, expected) in [("min", [0.0, -40.0, -40.0]), ("max", [120.0, 52.0, 40.0])] {
        for (axis, expected) in expected.into_iter().enumerate() {
            let actual = measured["bodies"][0]["bbox"][key][axis].as_f64().unwrap();
            assert!((actual - expected).abs() < 1e-6, "{key}[{axis}]: {actual} vs {expected}");
        }
    }
    assert_eq!(measured["bodies"][0]["faces"], expected["bodies"][0]["faces"]);
}

/// The rail above, drilled before its rounds, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save --allow-errors`): the rounds built at 1 mm and were then edited to 4 mm, which that
/// release refused, so the file keeps the rail with its edges sharp. Opening shows it as saved.
/// The rebuild now makes the rounds and shows the body rounded, which is said; Undo shows it as saved.
/// It is at the volume of the same rail rounded first and drilled after (the
/// rounds and the holes take the same material off in either order).
#[test]
fn narrow_shoulder_rounds_refused_by_0_69_0_build_when_opened() {
    let error = |s: &Session| s.model.results.iter().find_map(|r| r.error.clone());
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/narrow-shoulder-rounds-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    let refused = error(&s);
    assert!(refused.as_deref().is_some_and(|e| e.contains("a contact line leaves the face it rolls on")), "{refused:?}");
    let saved = valid_volume(&mut s, "Rail");
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Rail");
    assert_eq!(error(&s), None, "the rounds build now");
    assert!((valid_volume(&mut s, "Rail") - saved).abs() < 1e-6, "Undo: as saved");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(error(&s), None);
    let rounded = valid_volume(&mut s, "Rail");
    let expected = valid_volume(&mut drilled_rail(false), "Rail");
    assert!((rounded - expected).abs() < 1e-5, "{rounded} against {expected}");
    assert!(rounded < saved - 1.0, "the rounds take material off: {rounded} against {saved}");
}

/// #22150: a boss of radius 3, 8 tall, stands 0.5 mm out of the side x = 6 of a block 20 tall
/// (axis at x = 3.5), and the arc round its top is rounded 2 mm, wider than the top's 0.5. The
/// ball's contact on the top lies 1 mm from the axis, inside the block, so the round takes the
/// whole top and ends on the block's side. `h` over the ball's centre (z = 6) the boss is left
/// within `p = 1 + sqrt(4 - h^2)` of its axis, in front of the side the segment
/// `A(p) = p^2 acos(2.5 / p) - 2.5 sqrt(p^2 - 6.25)`, up to `h = sqrt(1.75)` where `p = 2.5`. The
/// round takes `2 A(3)` less the integral of `A(p(h))` up to there, 1.3521686191. The block and
/// the boss are `6 24 20 + 8 A(3)`. It was refused as larger than the faces beside its edges.
#[test]
fn a_round_wider_than_a_boss_top_takes_it_and_ends_on_the_block_side() {
    for overflow in ["roll_past", "keep_edges"] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [6, 24]}));
        run(&mut s, "sketch.circle.center", json!({"center": [3.5, 4], "radius": 3}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "S", "profiles": [{"point": [1, 12]}, {"point": [3.5, 4]}], "distance": 20, "body_name": "Part"}),
        );
        run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [{"point": [6.25, 4]}], "distance": 8, "operation": "join"}));
        let before = valid_volume(&mut s, "Part");
        let segment = 9.0 * (2.5_f64 / 3.0).det_acos() - 2.5 * 2.75_f64.sqrt();
        assert!((before - (2880.0 + 8.0 * segment)).abs() < 1e-6, "{before}");
        run(&mut s, "solid.fillet", json!({"edges": [[6.5, 4, 8]], "radius": "2 mm", "overflow": overflow, "body": "Part"}));
        let taken = before - valid_volume(&mut s, "Part");
        assert!((taken - 1.3521686191).abs() < 1e-6, "{overflow}: {taken}");
    }
}

/// #22150: a slot (9 wide, ends of radius 4.5 about x = -3 and 3) cut into the wall of a bore of
/// radius 19 about y, 0.5 mm from the bore's flat floor y = 20, and the slot's rim rounded 1 mm.
/// The ball's contact on the bore's wall lies 0.5 mm under the floor, so along the slot's near side
/// the round takes the whole strip and ends on the floor. It was refused as running off a face into
/// the material. What it takes is the material above the floor farther than 1 from every point at
/// least 20 from the bore's axis and at least 1 outside the slot, integrated apart from the kernel
/// over the slot's rim: 6.23072 to 2e-6.
#[test]
fn a_slot_rim_round_wider_than_the_strip_to_the_bore_floor_ends_on_the_floor() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 58, "corner": [-30, 13, -31], "body_name": "Part"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 20, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Bore"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 19}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bore", "direction": "negative", "distance": 15, "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 37], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Slot"}));
    run(&mut s, "sketch.line", json!({"points": [[-3, 20.5], [3, 20.5]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [3, 20.5], "end": [3, 29.5], "through": [7.5, 25]}));
    run(&mut s, "sketch.line", json!({"points": [[3, 29.5], [-3, 29.5]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-3, 29.5], "end": [-3, 20.5], "through": [-7.5, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "direction": "negative", "distance": 19.7, "operation": "cut"}));
    let before = valid_volume(&mut s, "Part");
    let (end, corner) = (17.4570902503, 17.8905);
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[-7.5, 25, end], [0, 20.5, 19], [6.3978, 22.0496, corner], [6.3978, 27.9504, corner], [0, 29.5, 19]], "radius": "1 mm", "body": "Part"}),
    );
    let taken = before - valid_volume(&mut s, "Part");
    assert!((taken - 6.23072).abs() < 5e-5, "{taken}");
}

/// The two shapes above, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save --allow-errors`):
/// each round built narrow and was then widened past the face beside it, which that release
/// refused, so the file keeps the edge sharp. Opening shows it as saved. The rebuild now makes
/// the round and shows the body rounded, which is said, with the volume taken off that the tests
/// above derive; Undo shows it as saved.
#[test]
fn rounds_wider_than_the_face_beside_them_refused_by_0_69_0_build_when_opened() {
    let error = |s: &Session| s.model.results.iter().find_map(|r| r.error.clone());
    for (name, taken, within) in [
        ("boss-round-wider-than-its-top-refused-0.69.0.sc", 1.3521686191, 1e-6),
        ("slot-rim-round-wider-than-the-strip-refused-0.69.0.sc", 6.23072, 5e-5),
    ] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": fixture(name)}));
        assert_eq!(s.model.recomputed, 0, "{name}: shown as saved at once");
        assert!(error(&s).is_some(), "{name}: 0.69.0 refused the round");
        let saved = valid_volume(&mut s, "Part");
        let said = s.settle_recheck(true).join(" ");
        crate::tests::rebuilt_then_undone(&mut s, &said, "Part");
        assert_eq!(error(&s), None, "{name}: the round builds now");
        assert!((valid_volume(&mut s, "Part") - saved).abs() < 1e-6, "{name}: Undo: as saved");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(error(&s), None, "{name}");
        let off = saved - valid_volume(&mut s, "Part");
        assert!((off - taken).abs() < within, "{name}: {off}");
    }
}

/// The part of #38631: a 7 mm high L with a 5 mm step at x = 20 and a boss on the lower ledge, flush
/// with its wall y = 10. The boss's foot ends at x = `foot`. The step's outer corner is rounded
/// 4 mm, then its inner corner.
fn stepped_block_with_flush_boss(foot: f64, square: bool) -> Session {
    let mut s = Session::default();
    let outline = |s: &mut Session, points: &[[f64; 2]]| {
        for ends in points.windows(2) {
            run(s, "sketch.line", json!({"points":ends}));
        }
    };
    run(&mut s, "sketch.create", json!({"plane":"XY", "name":"L"}));
    outline(&mut s, &[[0.0, 0.0], [40.0, 0.0], [40.0, 15.0], [20.0, 15.0], [20.0, 10.0], [0.0, 10.0], [0.0, 0.0]]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"L", "profiles":"all", "distance":7, "operation":"new_body"}));
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,3,0],"x_dir":[1,0,0],"y_dir":[0,0,1]}, "name":"Boss"}));
    if square {
        outline(&mut s, &[[foot - 6.0, 5.0], [foot, 5.0], [foot, 9.0], [foot - 6.0, 9.0], [foot - 6.0, 5.0]]);
    } else {
        // axis at z = 5, so the circle meets the top z = 7 at sqrt(16 - 4) from it
        run(&mut s, "sketch.circle.center", json!({"center":[foot - 12.0_f64.sqrt(), 5], "radius":4}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Boss", "profiles":"all", "distance":-7, "operation":"join"}));
    for corner in [15, 10] {
        run(&mut s, "solid.fillet", json!({"body":"Body1", "edges":[[20,corner,3.5]], "radius":4, "tangent_chain":false}));
    }
    s
}

/// The boss's section above the top z = 7: a 6 x 2 rectangle, or the segment of the 4 mm circle
/// beyond a chord 2 from its centre, 16 acos(1/2) - 2 sqrt(12).
fn flush_boss_section(square: bool) -> f64 {
    if square { 12.0 } else { 16.0 * std::f64::consts::PI / 3.0 - 2.0 * 12.0_f64.sqrt() }
}

/// The volume of [`stepped_block_with_flush_boss`] with the second round running smoothly into the
/// first. The L is 500 mm2. The first round, centred at (24, 11), takes 16 - 4 pi off it. The second
/// one's ball touches y = 10 and the first round, so its centre is at y = 14 and 8 from (24, 11):
/// x = 24 - sqrt(55) = 16.584. It fills the polygon (x, 14), (x, 10), (20, 10), (20, 11), (24, 11),
/// of area 2.5 sqrt(55) - 4, less a sector of 4 mm at each centre. Their angles add up to a right
/// angle, so the two sectors are 4 pi together. The sum is 480 + 2.5 sqrt(55), and the boss.
fn smooth_stepped_block_volume(square: bool) -> f64 {
    7.0 * (480.0 + 2.5 * 55.0_f64.sqrt() + flush_boss_section(square))
}

fn assert_stepped_block(s: &mut Session, expected: f64, faces: usize, what: &str) {
    let volume = valid_volume(s, "Body1");
    assert!((volume - expected).abs() < 1e-6, "{what}: {volume} against {expected}");
    let measured = run(s, "inspect.measure", json!({"bodies":["Body1"]}));
    assert_eq!(measured["bodies"][0]["closed"], true, "{what}");
    assert_eq!(measured["bodies"][0]["faces"], faces, "{what}");
}

/// #38631. On the bare wall the second round would start at x = 16, but it rolls onto the first
/// round and starts at x = 16.584. A boss whose foot ends short of that is not in its way, also
/// between the two, where the round stopped at a flat ledge.
#[test]
fn round_rolls_onto_the_round_beside_it_past_a_flush_boss() {
    // The L's 8 faces and the two rounds, less the step's flat, and the boss: a round one adds its
    // side and one end, a square one three sides and one end (the other end is flush).
    for (square, faces) in [(false, 11), (true, 13)] {
        for foot in [15.96, 16.3, 16.5, 16.57] {
            let what = format!("square {square}, foot at {foot}");
            let mut s = stepped_block_with_flush_boss(foot, square);
            assert_stepped_block(&mut s, smooth_stepped_block_volume(square), faces, &what);
        }
    }
}

/// With the foot inside the band the second round really has, from x = 16.584, too: 0.016 mm inside it
/// and further in. Above the L's top the boss carries the wall y = 10 on past the round's end, and
/// 0.70.0 left the ledge with the foot at 16.6. The round's section doesn't depend on the boss, whose
/// own part above the top is the same wherever its foot is, so the volume is the one above
/// ([`smooth_stepped_block_volume`]).
#[test]
fn round_with_a_flush_boss_inside_its_band_rolls_onto_the_round_beside_it() {
    for (square, faces) in [(false, 11), (true, 13)] {
        for foot in [16.6, 16.7] {
            let mut s = stepped_block_with_flush_boss(foot, square);
            assert_stepped_block(&mut s, smooth_stepped_block_volume(square), faces, &format!("square {square}, foot at {foot}"));
        }
    }
}

/// #38631, the step after: a 0.5 mm round along the top, from the boss's foot over both rounds to
/// the end x = 40. Its section takes a = 0.25 (1 - pi/4) off. Along the lines from the foot to
/// x = 24 - sqrt(55) and from 24 to 40 that is a times the length. Both 4 mm arcs turn by
/// asin(sqrt(55)/8), and the section's centroid lies as far outside the one as inside the other, so
/// together they count as 8 times that angle. Under the top the boss's side bulges past its foot, so
/// the round loses less there: the integral over the depth t of
/// (0.5 - sqrt(0.25 - (0.5 - t)^2)) (sqrt(16 - (2 - t)^2) - sqrt(12)) from 0 to 0.5, 0.003248032.
#[test]
fn top_round_follows_two_rounds_beside_a_flush_boss() {
    let foot = 16.3;
    let mut s = stepped_block_with_flush_boss(foot, false);
    run(&mut s, "solid.fillet", json!({"body":"Body1", "edges":[[30,15,7],[19.32,11,7],[17.4,10.25,7]], "radius":0.5, "tangent_chain":true}));
    let root = 55.0_f64.sqrt();
    let length = (24.0 - root - foot) + 8.0 * (root / 8.0).det_asin() + 16.0;
    let taken = 0.25 * (1.0 - std::f64::consts::FRAC_PI_4) * length - 0.003_248_032;
    // one new face along each of the two lines and the two arcs
    assert_stepped_block(&mut s, smooth_stepped_block_volume(false) - taken, 15, "0.5 mm along the top");
}

/// [`stepped_block_with_flush_boss`] with a round boss and its foot at 16.3, saved by SolidCraft
/// 0.70.0 (`solidcraft-cli run --save`), which left the ledge. Opening shows it as saved. The
/// rebuild says that the body came out differently and keeps the saved one; Undo shows the smooth
/// round.
#[test]
fn ledge_beside_a_flush_boss_saved_by_0_70_0_is_kept_until_undone() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/fillet-ledge-beside-boss-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    let ledge = 7.0 * (488.0 + 1.5 * 7.0_f64.sqrt() + 8.0 * 0.75_f64.det_asin() + flush_boss_section(false));
    assert_stepped_block(&mut s, ledge, 12, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    assert_stepped_block(&mut s, ledge, 12, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert_stepped_block(&mut s, smooth_stepped_block_volume(false), 11, "rebuilt");
}

/// The cursor is 1.3 mm from B, outside A's 2 * 0.5 + 0.001 mm window.
/// Its projected foot is only 0.8 mm from B and must not set the ghost observation.
#[test]
fn projected_edge_picks_keep_two_body_cursor_ghost_window() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":100,"height":100,"corner":[0,0,0],"body_name":"A"}));
    run(&mut s, "solid.box", json!({"length":100,"width":100,"height":100,"corner":[0.8,-100,0],"body_name":"B","operation":"new"}));
    let p = json!({"edges":[[-0.5,0,50],[100.8,-100,50]],"radius":1,"distance":1});
    for cmd in ["solid.fillet", "solid.chamfer", "solid.dogbone"] {
        assert!(edge_points_before(&s, &p, cmd).is_ok(), "main accepts {cmd}");
        let picks = super::edge_points(&s, &p, cmd).unwrap();
        assert_eq!(picks.body, None);
        assert_eq!(picks.points.len(), 2);
        // A's vertical edge has x=y=0; B's pick is already on its vertical edge.
        assert!(picks.points[0].dist(Vec3::new(0.0, 0.0, 50.0)) < 1e-6);
        assert_eq!(picks.points[1], Vec3::new(100.8, -100.0, 50.0));
    }
}

/// Fixes #34471: a mitre split leaves a 3.46 degree strip of an R10 slot end that runs on
/// tangentially into a plane, and an R4 or R5 round on the edge between the mitre and the strip
/// failed with status 1001 (R0.5 to R3.5 built). The ball touches the mitre and the plane past
/// the strip at every radius, so the strip is used up. The kept piece's volume is the 2D
/// derivation in the issue (the section's area by Green's theorem, less the area between the
/// corner and the ball, times the 10 mm depth): R4 4465.291 mm^3, R5 4422.723 mm^3, rounded to
/// the thousandth.
#[test]
fn a_round_past_a_mitred_slot_end_strip_rolls_onto_the_plane_beyond() {
    for (radius, expected) in [(4.0, 4465.291), (5.0, 4422.723)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 105, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Tab"}));
        run(&mut s, "sketch.line", json!({"points": [[70.0, 10.0], [70, -10], [36.904746, -10.00142], [51.339746, 15.0]]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [60.0, 10.0], "start": [70.0, 10.0], "end": [51.339746, 15.0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Tab", "distance": 10, "body_name": "Tab", "name": "Tab"}));
        run(
            &mut s,
            "solid.split_body",
            json!({"body": "Tab", "plane": {"origin": [51.657752, 100, 15.514244], "normal": [0.76903, 0, 0.63922]}, "keep_name_at": [50, 100, 0]}),
        );
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[51.657752, 100, 15.514244]], "radius": radius, "tangent_chain": true, "body": "Tab", "name": "Fillet"}),
        );
        let got = valid_volume(&mut s, "Tab");
        assert!((got - expected).abs() < 5e-3, "R{radius}: {got} mm^3, expected {expected}");
    }
}

/// #34473's plate: a 20 mm plate with a 50° tip, its top edges rounded 5 mm ("Round").
fn rounded_tip_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 105, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, -1]}, "name": "Outline"}));
    run(&mut s, "sketch.line", json!({"points": [[-685.56, 952.4], [-535.56, 952.4], [-535.56, 1012.4], [-635.7117, 1012.4]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 20, "body_name": "Pad", "name": "Pad"}));
    run(
        &mut s,
        "solid.fillet",
        json!({
            "edges": [[-610.56, 125, -952.4], [-535.56, 125, -982.4], [-585.6358, 125, -1012.4], [-660.6358, 125, -982.4]],
            "radius": "5", "body": "Pad", "name": "Round"
        }),
    );
    s
}

/// The volume of `body` after #34473's later round: the tip's vertical edge (at height `y`)
/// rounded 4.8 mm with its tangent chain.
fn round_the_tip(s: &mut Session, body: &str, y: f64) -> f64 {
    let params = json!({"edges": [[-685.56, y, -952.4]], "radius": "4.8", "tangent_chain": true, "body": body, "name": "MitreFillet"});
    s.execute("solid.fillet", &params).unwrap_or_else(|e| panic!("the tip of {body}: {e}"));
    valid_volume(s, body)
}

/// #34473: a 20 mm plate with a 50° tip, its top edges rounded 5 mm, then the tip's vertical edge
/// rounded 4.8 mm with its tangent chain (the vertical edge and the mitre where the two top rounds
/// meet). The plate as the Round left it builds; the same plate moved by nothing, or mirrored, is
/// refused ("SMLib's result is not a closed solid"). Neither changes the shape: a move by zero is
/// the identity and a mirror image is congruent, so each takes the original's round and its volume.
/// On the original the later round meets the Round's mitre and is made with the Round's edges
/// again from the plate before them (the kernel's record of a body's rounds, `Body::rounds`);
/// the move and the mirror leave the moved body no such record, so the round is made on the
/// rounded plate alone, which SMLib leaves open.
#[test]
fn a_moved_or_mirrored_rounded_tip_takes_the_round_its_original_takes() {
    let mut original = rounded_tip_plate();
    let want = round_the_tip(&mut original, "Pad", 112.5);

    let mut moved = rounded_tip_plate();
    run(&mut moved, "solid.move", json!({"bodies": ["Pad"], "translate": [0, 0, 0]}));
    let got = round_the_tip(&mut moved, "Pad", 112.5);
    assert!((got - want).abs() <= 1e-6 * want, "moved by nothing: {got} vs {want}");

    let mut mirrored = rounded_tip_plate();
    run(&mut mirrored, "solid.mirror", json!({"bodies": ["Pad"], "plane": {"origin": [0, 105, 0], "normal": [0, 1, 0]}}));
    let got = round_the_tip(&mut mirrored, "Pad (2)", 97.5);
    assert!((got - want).abs() <= 1e-6 * want, "mirrored: {got} vs {want}");
}

/// #34473 saved and opened again: the copy taken from the file's saved model (nothing evaluated
/// again) still takes the later round. The saved model keeps the rounds a move or a mirror carried
/// as the body moved and the move's matrix, and reading moves them again; a model that kept only
/// the rounds that made a body opened the copy without them, and the round was made on the
/// rounded plate alone, which SMLib leaves open ("not a closed solid").
#[test]
fn a_reopened_moved_or_mirrored_rounded_tip_takes_the_round_its_original_takes() {
    let mut original = rounded_tip_plate();
    let want = round_the_tip(&mut original, "Pad", 112.5);
    let reopened = |s: &Session| {
        let saved = s.model.saved(&s.doc).expect("the model can be saved");
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        let kept = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&bytes)).unwrap().geometry().expect("the file keeps its model");
        let opened = Session::opened(solidcraft_io::read_design(&bytes).unwrap(), Some(&kept));
        assert_eq!(opened.model.last_recomputed, 0, "taken from the file, not evaluated");
        opened
    };
    for (what, command, params, body, y) in [
        ("moved by nothing", "solid.move", json!({"bodies": ["Pad"], "translate": [0, 0, 0]}), "Pad", 112.5),
        ("mirrored", "solid.mirror", json!({"bodies": ["Pad"], "plane": {"origin": [0, 105, 0], "normal": [0, 1, 0]}}), "Pad (2)", 97.5),
    ] {
        let mut s = rounded_tip_plate();
        run(&mut s, command, params);
        let mut opened = reopened(&s);
        let got = round_the_tip(&mut opened, body, y);
        assert!((got - want).abs() <= 1e-6 * want, "{what}, reopened: {got} vs {want}");
    }
}

/// #34474 review: a 40 × 40 × 20 plate ("Plate") with a 20 × 20 pocket 12 deep, the pocket's
/// rim edges at its inside corner `(10, 10, 20)` rounded 3 mm ("Rim"), which meet in a mitre.
fn rounded_pocket_plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 20, "body_name": "Plate", "name": "Plate"}));
    let pocket = json!({"corner": [10, 10, 8], "length": 20, "width": 20, "height": 20, "operation": "cut", "targets": ["Plate"], "name": "Pocket"});
    run(&mut s, "solid.box", pocket);
    run(&mut s, "solid.fillet", json!({"edges": [[20, 10, 20], [10, 20, 20]], "radius": "3", "body": "Plate", "name": "Rim"}));
    s
}

/// The mitre seam where the Rim's two rounds meet, at the pocket's inside corner.
const POCKET_SEAM: [f64; 3] = [9.121320343559642, 9.121320343559642, 19.121320343559642];

/// #11335: the reported steps. A 100 x 60 plate, 20 mm high, its four top edges rounded 10 mm, then
/// its four bottom ones, then the corner 2 mm at the three places picked in the report: on its
/// upper mitre, just below where the mitres meet, and on its lower mitre. The corner is rounded all
/// the way up (10.942129 mm³ less, worked out in the kernel's test of it).
#[test]
fn the_corner_of_a_plate_with_fully_rounded_sides_takes_a_round() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -450, 0], "length": 100, "width": 60, "height": 20, "body_name": "Block"}));
    let rim = |z: f64| json!([[40, -450, z], [90, -420, z], [40, -390, z], [-10, -420, z]]);
    for (z, name) in [(20.0, "Top"), (0.0, "Bottom")] {
        run(&mut s, "solid.fillet", json!({"edges": rim(z), "radius": "10 mm", "body": "Block", "name": name}));
    }
    let before = volume(&mut s);
    let picks = json!([
        [-6.417231970900403, -446.41723197090045, 17.500542662473794],
        [-10.0, -450.0, 9.95],
        [-6.453059651191413, -446.4530596511914, 2.474462764150937]
    ]);
    run(&mut s, "solid.fillet", json!({"edges": picks, "radius": "2 mm", "body": "Block", "name": "Corner"}));
    let taken = before - volume(&mut s);
    assert!((taken - 10.942129).abs() < 2e-5, "{taken}");
}

/// #34474 review: the pocket's mitre seam picked alone, rounded 1 mm without its tangent chain.
/// On the plate the Rim made it is refused, as in 0.69.0 and main (it has no round of its own).
/// On a copy, moved (by nothing or by 10 mm) or mirrored, 0.69.0 and main kept no rounds on
/// record and rounded the seam as an edge of its own: one closed solid of 27120.686664 mm³
/// (27120.154840 before it; 0.69.0's command line, SMLib's check after each step, gives
/// 27120.68666370885 for the moved copies and 27120.68666370884 for the mirrored one). The copy
/// now carries the Rim's rounds; the seam is still between them alone, so it is taken with the
/// rounds the copy was made by (none), as before.
#[test]
fn a_pocket_mitre_seam_picked_alone_on_a_moved_or_mirrored_copy_is_rounded_as_in_0_69_0() {
    let seam = |s: &mut Session, body: &str, at: [f64; 3]| {
        let params = json!({"edges": [at], "radius": "1", "tangent_chain": false, "body": body, "name": "Seam"});
        s.execute("solid.fillet", &params)
    };
    let mut original = rounded_pocket_plate();
    let refused = seam(&mut original, "Plate", POCKET_SEAM).expect_err("the seam on the original has no round of its own");
    assert!(refused.to_string().contains("where earlier rounds meet (a mitre)"), "{refused}");

    let [x, y, z] = POCKET_SEAM;
    for (what, command, params, body, at) in [
        ("moved by nothing", "solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 0]}), "Plate", POCKET_SEAM),
        ("moved by 10 mm", "solid.move", json!({"bodies": ["Plate"], "translate": [10, 0, 0]}), "Plate", [x + 10.0, y, z]),
        (
            "mirrored",
            "solid.mirror",
            json!({"bodies": ["Plate"], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}),
            "Plate (2)",
            [100.0 - x, y, z],
        ),
    ] {
        let mut s = rounded_pocket_plate();
        run(&mut s, command, params);
        seam(&mut s, body, at).unwrap_or_else(|e| panic!("{what}: the seam on the copy is rounded as 0.69.0 and main round it: {e}"));
        let got = valid_volume(&mut s, body);
        assert!((got - 27120.686664).abs() <= 1e-6, "{what}: {got} vs 0.69.0's and main's 27120.686664");
    }
}

/// #34474 review: a prism on `points` ("A"), its top edges rounded `top` and its bottom edges
/// `bottom` (none where `None`), mirrored in x = -60, then the copy's upright edge at
/// (-120, 0, `at`) rounded `radius` with its tangent chain: what that round takes off the copy.
fn taken_by_the_upright_round_of_a_mirrored_prism(points: [[f64; 2]; 4], height: f64, top: f64, bottom: Option<f64>, at: f64, radius: f64) -> f64 {
    let rim = |z: f64| -> Vec<[f64; 3]> {
        let next = points.iter().cycle().skip(1);
        points.iter().zip(next).map(|(a, b)| [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), z]).collect()
    };
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": height, "body_name": "A", "sketch": "S"}));
    run(&mut s, "solid.fillet", json!({"edges": rim(height), "radius": top, "body": "A", "tangent_chain": true}));
    if let Some(bottom) = bottom {
        run(&mut s, "solid.fillet", json!({"edges": rim(0.0), "radius": bottom, "body": "A", "tangent_chain": true}));
    }
    run(&mut s, "solid.mirror", json!({"bodies": ["A"], "plane": {"origin": [-60, 0, 0], "normal": [1, 0, 0]}}));
    let before = valid_volume(&mut s, "A (2)");
    run(&mut s, "solid.fillet", json!({"edges": [[-120.0, 0.0, at]], "radius": radius, "body": "A (2)", "tangent_chain": true}));
    before - valid_volume(&mut s, "A (2)")
}

/// #34474 review, first kind (11 of 12): top edges 4 mm, bottom edges 2 mm, then a 60° upright edge
/// of the mirrored copy 2 mm. Blending it again with the rounds the mirror carried fails, as it does
/// on the original ("Corner Edge Computation Failure"); the copy takes the round with the rounds made
/// on it (none), as 0.72.0 and main do. By hand, with `K = √3 − π/3` what a unit round takes of a 60°
/// corner's section: 24 mm of sharp corner `K · 4 · 24`, the 2 mm bottom rim `K · 2 · 2³/3`, and
/// under the 4 mm top rim 6.912764154956 (the ball's centre runs up a quarter ellipse; the area it
/// leaves, integrated over the rim's height): 76.311227467 mm³.
#[test]
fn a_mirrored_prism_takes_an_upright_round_its_carried_rounds_do_not_blend_with() {
    let points = [[0.0, 0.0], [50.0, 0.0], [50.0, 34.64101615137754], [20.000000000000004, 34.64101615137754]];
    let k = 3f64.sqrt() - std::f64::consts::PI / 3.0;
    let want = k * (4.0 * 24.0 + 16.0 / 3.0) + 6.912764154956;
    let taken = taken_by_the_upright_round_of_a_mirrored_prism(points, 30.0, 4.0, Some(2.0), 13.5, 2.0);
    assert!((taken - want).abs() < 1e-6, "{taken} vs {want}");
}

/// #34474 review, second kind (1 of 12): top edges 3 mm, then a 60° upright edge 3 mm, which the
/// original takes; on the mirrored copy the blend with the carried rounds comes out open ("not a
/// closed solid") and the round is made with the copy's own. By hand 17 mm of sharp corner and the
/// 3 mm rim, whose corner is a sphere's: `K (9 · 17 + 2 · 3³/3) = K · 171` = 117.109906840 mm³.
#[test]
fn a_mirrored_prism_takes_the_upright_round_its_original_takes_where_the_blend_comes_out_open() {
    let points = [[0.0, 0.0], [50.0, 0.0], [70.0, 34.64101615137754], [20.000000000000004, 34.64101615137754]];
    let want = (3f64.sqrt() - std::f64::consts::PI / 3.0) * 171.0;
    let taken = taken_by_the_upright_round_of_a_mirrored_prism(points, 20.0, 3.0, None, 9.0, 3.0);
    assert!((taken - want).abs() < 1e-6, "{taken} vs {want}");
}

/// #35335: one fillet rounds the 1,024 upright edges of 256 studs; it took at most 1,000 edges.
/// A 132 × 132 × 3 plate with 16 × 16 studs 4 × 4 × 3 on it, 8 apart, is 52272 + 256 × 48 =
/// 64560 mm³. Each upright edge rounded with r = 0.5 takes off r²(1 − π/4) × 3, so the 1,024 take
/// 768(1 − π/4) and leave 63792 + 192π. One edge more than the limit is refused, naming it.
#[test]
fn one_fillet_rounds_the_1024_upright_edges_of_256_studs() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":132, "width":132, "height":3, "corner":[0,0,0], "operation":"new", "name":"A", "body_name":"A"}));
    run(&mut s, "solid.box", json!({"length":4, "width":4, "height":3, "corner":[4,4,3], "operation":"join", "name":"B", "targets":["A"]}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features":["B"], "dir1":[1,0,0], "count1":16, "spacing1":8, "dir2":[0,1,0], "count2":16, "spacing2":8}),
    );
    let edges: Vec<[f64; 3]> = (0..16)
        .flat_map(|j| (0..16).map(move |i| (4.0 + 8.0 * f64::from(i), 4.0 + 8.0 * f64::from(j))))
        .flat_map(|(x, y)| [[x, y, 4.5], [x + 4.0, y, 4.5], [x, y + 4.0, 4.5], [x + 4.0, y + 4.0, 4.5]])
        .collect();
    assert_eq!(edges.len(), 1024);

    let too_many = json!({"edges": vec![[0.0, 0.0, 4.5]; crate::schema::MAX_EDGE_PICKS + 1], "radius":0.5, "body":"A"});
    let refused = s.execute("solid.fillet", &too_many).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(refused.contains("the selection has 4097 edges and one feature takes at most 4096"), "{refused}");

    run(&mut s, "solid.fillet", json!({"edges": edges, "radius":0.5, "body":"A"}));
    let value = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(value["body_count"], 1);
    let volume = value["total"]["volume_mm3"].as_f64().unwrap();
    let expected = 63792.0 + 192.0 * std::f64::consts::PI;
    assert!((volume - expected).abs() < 1e-6, "{volume} vs {expected}");
}

/// #28674: the triangular upper prism changes the turn at each upright
/// rail's step, so the two ten-millimetre sections remove different areas.
#[test]
fn step_corner_rounds_and_chamfers_on_the_reported_triangular_prism() {
    let (width, depth, height) = (68.0_f64, 28.0_f64, 10.0_f64);
    let slope = (depth / width).det_atan();
    let before = width * depth * height + width * depth / 2.0 * height;
    for (x, y, turn) in [(-33.0, -13.0, std::f64::consts::FRAC_PI_2 + slope), (35.0, 15.0, std::f64::consts::PI - slope)] {
        for (command, size) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-33, -13], "p1": [35, 15]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": height, "body_name": "Block"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": height}));
            run(&mut s, "sketch.line", json!({"points": [[-33, -13], [35, 15], [-33, 15]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": height, "operation": "join", "targets": ["Block"]}));
            assert!((volume(&mut s) - before).abs() < before * 1e-9);
            run(&mut s, command, json!({"edges": [[x, y, 5], [x, y, 15]], size: 2, "tangent_chain": true}));
            // Exterior turns are pi/2 below the step and pi minus the
            // triangle's interior angle above it. The zero-thickness step
            // adds no volume: sum the two constant-section removals.
            let area = |t: f64| {
                if command == "solid.fillet" { 4.0 * ((t / 2.0).det_tan() - t / 2.0) } else { 4.0 * t.det_sin() / 2.0 }
            };
            let expected = before - height * area(std::f64::consts::FRAC_PI_2) - height * area(turn);
            let actual = volume(&mut s);
            assert!((actual - expected).abs() < expected * 1e-9, "{command} at ({x}, {y}): {actual} vs {expected}");
            let measured = run(&mut s, "inspect.measure", json!({}));
            assert_eq!(measured["body_count"], 1);
            assert_eq!(measured["bodies"][0]["closed"], true);
            assert_eq!(measured["bodies"][0]["kernel"]["shells"], 1);
        }
    }
}

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name)
}

fn total_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// `tunnel-rim-round-0.69.0.sc` was saved by SolidCraft 0.69.0: a block cut by a tunnel whose
/// arch climbs 13 degrees ahead of x = 0, its end cut off by a wall turned 3 degrees, and a
/// 0.3 mm round on the wall's rim up the tunnel's side and arch, which 0.69.0 refused ("the
/// fillet is larger than the faces beside its edges allow"): along the sliver behind x = 0 the
/// ball's contact crosses the seam between the side and the arch. Opened now, the round builds
/// (each piece of the rim edge rolls over whole): the rebuild says so and shows the rounded body, about
/// 0.1176 mm3 smaller, with the round's two new faces; Undo shows it as saved.
#[test]
fn a_rim_round_across_a_climbing_tunnel_seam_saved_by_0_69_0_now_builds() {
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": fixture("tunnel-rim-round-0.69.0.sc")}));
    let saved = total_volume(&mut opened);
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Body1");
    assert!((total_volume(&mut opened) - saved).abs() < 1e-9, "Undo: as saved");
    run(&mut opened, "edit.redo", json!({}));
    let round = opened.doc.features.iter().find(|f| f.name == "Rim round").map(|f| f.id).unwrap();
    assert!(opened.model.result(round).is_some_and(|r| r.error.is_none()));
    let state = opened.model.state();
    assert_eq!(state.bodies.len(), 1);
    assert!(state.bodies[0].body.validity().is_empty(), "{:?}", state.bodies[0].body.validity());
    drop(state);
    // the block less both tunnels and the wall, as 0.69.0 saved it without the round
    let taken = saved - total_volume(&mut opened);
    assert!((taken - 0.1176).abs() < 0.01, "{taken}");
}

/// `offset-face-beside-round-0.69.0.sc` was saved by SolidCraft 0.69.0: a 20 x 20 x 10 block, a
/// 2 mm round on one top edge and the face beside it moved out 1 mm, the round put back on the
/// moved face. Opened now, it rebuilds as saved: the split at seam crossings never runs for a
/// put-back round.
#[test]
fn an_offset_face_beside_a_round_saved_by_0_69_0_opens_unchanged() {
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": fixture("offset-face-beside-round-0.69.0.sc")}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    // 20 x 21 x 10, less a quarter-round of 2 mm along 20 mm
    let expected = 4200.0 - 20.0 * (4.0 - std::f64::consts::PI);
    assert!((total_volume(&mut opened) - expected).abs() < 1e-6, "{}", total_volume(&mut opened));
}

/// The issue's drafted box (tangency-labs/solidcraft#36776): 50 x 30 x 14, its walls leaning 25
/// degrees about z = 18, R 8 on its top edges, moved by 0 or mirrored in the plane y = -60 as
/// `copy` says, then its corner edges and the mitres above them rounded `r`. The volume the last
/// round takes off, and the faces it leaves.
fn leaning_corner_rounds(copy: &str, r: f64) -> (f64, u64) {
    let mut s = Session::default();
    leaning_box(&mut s, 25.0, 25.0);
    run(&mut s, "solid.fillet", json!({"body": "P", "radius": 8, "edges": [[25, -1.87, 14], [51.87, 15, 14], [25, 31.87, 14], [-1.87, 15, 14]]}));
    let (mut body, mut flip) = ("P", false);
    match copy {
        "moved" => drop(run(&mut s, "solid.move", json!({"bodies": ["P"], "translate": [0, 0, 0]}))),
        "mirrored" => {
            run(&mut s, "solid.mirror", json!({"bodies": ["P"], "plane": {"origin": [0, -60, 0], "normal": [0, 1, 0]}}));
            (body, flip) = ("P (2)", true);
        }
        _ => {}
    }
    let before = valid_volume(&mut s, body);
    let y = |y: f64| if flip { -120.0 - y } else { y };
    let edges: Vec<Value> = [(50.801335, 0.801335, 12.90924), (56.206334, 6.206334, 4.690473)]
        .iter()
        .flat_map(|&(x, out, z)| {
            [json!([x, y(-out), z]), json!([x, y(30.0 + out), z]), json!([50.0 - x, y(-out), z]), json!([50.0 - x, y(30.0 + out), z])]
        })
        .collect();
    run(&mut s, "solid.fillet", json!({"body": body, "radius": r, "edges": edges}));
    let taken = before - valid_volume(&mut s, body);
    (taken, run(&mut s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["faces"].as_u64().unwrap())
}

/// The 50 x 30 x 14 box `P` with its x walls leaning `x` degrees and its y walls `y`, about
/// z = 18.
fn leaning_box(s: &mut Session, x: f64, y: f64) {
    run(s, "solid.box", json!({"length": 50, "width": 30, "height": 14, "body_name": "P"}));
    let neutral = json!({"origin": [0, 0, 18], "normal": [0, 0, 1]});
    if x == y {
        run(s, "solid.draft", json!({"faces": ["F1:+x", "F1:-y", "F1:-x", "F1:+y"], "angle": x.to_string(), "neutral": neutral, "body": "P"}));
        return;
    }
    for (faces, angle) in [(["F1:+x", "F1:-x"], x), (["F1:-y", "F1:+y"], y)] {
        if angle != 0.0 {
            run(s, "solid.draft", json!({"faces": faces, "angle": angle.to_string(), "neutral": neutral, "body": "P"}));
        }
    }
}

/// tangency-labs/solidcraft#36776: rounded r 1 or 3 after the top's R 8, the corner edges of the
/// drafted box itself lost 101.0 and 166.5 mm³, those of a moved copy, which remembers no
/// earlier round, 7.9 and 71.8. A ball rolling in the rounded box leaves 7.9264244 and
/// 71.7698262 mm³ unreached there (integrated without the kernel in solidcore-ops'
/// `a_smaller_round_between_leaning_walls_runs_on_along_the_rim_rounds_mitre`), so the box, its
/// copy and its mirror image all lose that.
#[test]
fn corner_rounds_after_a_drafted_boxs_top_rounds_take_off_the_same_moved_or_not() {
    for (r, want) in [(1.0, 7.926_424_4), (3.0, 71.769_826_2)] {
        for copy in ["original", "moved", "mirrored"] {
            let (taken, faces) = leaning_corner_rounds(copy, r);
            // two volumes near 33 402.5 mm³, each measured to 1e-10 of itself
            assert!((taken - want).abs() < 1e-5, "{copy}, r {r}: {taken} mm³ off against {want}");
            assert_eq!(faces, 18, "{copy}, r {r}");
        }
    }
}

/// tangency-labs/solidcraft#36776: the top edges at R and the corner edges at a smaller r in one
/// fillet with a radius per edge make the solid that two fillets make. Also where the walls lean
/// by different angles, so that the top's rounds reach down a corner edge by different lengths
/// and the smaller round first runs along where one of them cuts the other's wall. In one
/// fillet those took off up to 24 mm³ more, and with one pair of walls leaning out were refused.
#[test]
fn corner_rounds_in_one_fillet_with_a_drafted_boxs_top_rounds_equal_two_fillets() {
    let mut wrong = Vec::new();
    for (x, y) in [(25.0, 25.0), (0.0, 5.0), (5.0, 0.0), (25.0, 10.0), (-10.0, 10.0), (-10.0, -10.0), (5.0, 5.01)] {
        let out = |lean: f64, z: f64| (18.0 - z) * lean.to_radians().det_tan();
        let top = [[25.0, -out(y, 14.0), 14.0], [50.0 + out(x, 14.0), 15.0, 14.0], [25.0, 30.0 + out(y, 14.0), 14.0], [-out(x, 14.0), 15.0, 14.0]];
        let (dx, dy) = (out(x, 2.0), out(y, 2.0));
        let corners = [[50.0 + dx, -dy, 2.0], [50.0 + dx, 30.0 + dy, 2.0], [-dx, -dy, 2.0], [-dx, 30.0 + dy, 2.0]];
        for (big_r, r) in [(4.0, 1.0), (4.0, 3.0)] {
            for n in [4, 1] {
                let corners = &corners[..n];
                let mut two = Session::default();
                leaning_box(&mut two, x, y);
                run(&mut two, "solid.fillet", json!({"body": "P", "radius": big_r, "edges": top}));
                run(&mut two, "solid.move", json!({"bodies": ["P"], "translate": [0, 0, 0]}));
                run(&mut two, "solid.fillet", json!({"body": "P", "radius": r, "edges": corners}));
                let two = valid_volume(&mut two, "P");
                let mut one = Session::default();
                leaning_box(&mut one, x, y);
                let edges: Vec<[f64; 3]> = top.iter().chain(corners).copied().collect();
                let radii: Vec<f64> = [big_r; 4].into_iter().chain(corners.iter().map(|_| r)).collect();
                let params = json!({"body": "P", "radius": big_r, "edges": edges, "edge_radii": radii, "fit": "exact", "corner": "rolling", "tangent_chain": false});
                let at = format!("walls {x} and {y}, R {big_r}, r {r}, {n} corners");
                match one.execute("solid.fillet", &params) {
                    Ok(_) => {
                        let one = valid_volume(&mut one, "P");
                        let off = (one - two).abs();
                        if off.is_nan() || off >= 1e-5 {
                            wrong.push(format!("{at}: {one} mm³ in one fillet, {two} in two"));
                        }
                    }
                    Err(e) => wrong.push(format!("{at}: {e}")),
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `leaning-corner-rounds-0.69.0.sc` was saved by SolidCraft 0.69.0: the drafted box of
/// tangency-labs/solidcraft#36776 with its R 8 top rounds and its corner edges rounded 3, which
/// took off 166.47 mm³ and left 38 faces. Opened now, the corners are the rolling ball's
/// (71.7698262 mm³ off, 18 faces): the rebuild says the body came out differently, keeps it as
/// saved, and Undo shows the rebuilt one.
#[test]
fn corner_rounds_on_a_drafted_box_saved_by_0_69_0_say_they_came_out_differently() {
    let rounded_top = 33_402.527_741_612_6;
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": fixture("leaning-corner-rounds-0.69.0.sc")}));
    let saved = total_volume(&mut opened);
    assert!((rounded_top - saved - 166.471_328_25).abs() < 1e-5, "shown as saved: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently") && said.contains("38 faces saved, 18 rebuilt"), "{said}");
    assert!((total_volume(&mut opened) - saved).abs() < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let taken = rounded_top - valid_volume(&mut opened, "P");
    assert!((taken - 71.769_826_2).abs() < 1e-5, "rebuilt: {taken}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// #36578: a curvature-continuous round at the feet of two bosses, r 8 and r 3 with their axes
/// 6 apart, just under the size that reaches past the smaller one. The intersection of the round
/// with the small boss runs almost along the plate at its end: a trace that turned a corner on a
/// knot line there stopped at once, as if the rest was a curve of its own, and the round was
/// refused.
///
/// The bosses stand where the report has them: with the small one at exactly (-4.8, 3.6), 0.9989
/// was refused before that corner was turned too. The volumes are 0.69.0's. Less the plate and the bosses (130047.375, exact below), they are
/// one multiple of the radius squared, which a round's section is.
#[test]
fn a_g2_round_at_the_feet_of_two_close_bosses_builds_just_under_the_small_boss() {
    let (big, small, apart) = (8.0_f64, 3.0_f64, 6.0_f64);
    let lens = small * small * ((apart * apart + small * small - big * big) / (2.0 * apart * small)).det_acos()
        + big * big * ((apart * apart + big * big - small * small) / (2.0 * apart * big)).det_acos()
        - 0.5 * ((small + big - apart) * (apart + small - big) * (apart - small + big) * (apart + small + big)).sqrt();
    let bare = 80.0 * 80.0 * 20.0 + 10.0 * (std::f64::consts::PI * (big * big + small * small) - lens);
    let mut per_square = Vec::new();
    for (radius, released) in [(0.99, 130_057.250_1), (0.998, 130_057.413_83), (0.9985, 130_057.424_11), (0.9989, 130_057.432_33)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner":[-40,-40,0], "length":80, "width":80, "height":20, "body_name":"Block"}));
        run(&mut s, "solid.cylinder", json!({"base":[0,0,20], "radius":8, "height":10, "operation":"join", "targets":["Block"]}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base":[-4.799999852084013,3.6000001972213083,20], "radius":3, "height":10, "operation":"join", "targets":["Block"]}),
        );
        run(
            &mut s,
            "solid.fillet",
            json!({"edges":[[6.399999802778684,-4.800000262961745,20]], "radius":radius, "body":"Block", "type":"curvature"}),
        );
        let built = volume(&mut s);
        assert!((built - released).abs() < 1e-3, "radius {radius}: {built}, 0.69.0 {released}");
        per_square.push((built - bare) / (radius * radius));
    }
    let (least, most) = per_square.iter().fold((f64::MAX, f64::MIN), |(a, b), &x| (a.min(x), b.max(x)));
    assert!(most - least < 1e-3 * most, "{per_square:?}");
}

/// `g2-round-two-close-bosses-0.69.0.sc` was saved by SolidCraft 0.69.0: the part of
/// [`a_g2_round_at_the_feet_of_two_close_bosses_builds_just_under_the_small_boss`] with its
/// 0.998 mm round. The families' pending result versions (`*-ssi-runs-on-past-knot-line.txt`)
/// rebuild it once on open: the same body, with nothing said and nothing unsaved. The round then
/// takes the size 0.99 mm and its own size back, each with 0.69.0's volume.
#[test]
fn a_g2_round_at_two_close_bosses_saved_by_0_69_0_reopens_as_saved_and_takes_another_size() {
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": fixture("g2-round-two-close-bosses-0.69.0.sc")}));
    let is = |s: &mut Session, when: &str, want: f64| {
        let got = total_volume(s);
        assert!((got - want).abs() < 1e-3, "{when}: {got}, 0.69.0 {want}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    };
    is(&mut opened, "shown as saved", 130_057.413_83);
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "{said:?}");
    is(&mut opened, "rebuilt", 130_057.413_83);
    let round = opened.doc.features.last().map(|f| f.id).unwrap();
    for (radius, want) in [("0.99 mm", 130_057.250_1), ("0.998 mm", 130_057.413_83)] {
        run(&mut opened, "timeline.edit", json!({"feature": round, "set": {"radius": radius}}));
        is(&mut opened, radius, want);
    }
}

/// #37891: a curvature-continuous round along the rim of a cylinder (or of a bore) and round the
/// edge of one of its round notches. 0.70.0 builds these; since #34501 they were refused with
/// "zero-length vector".
///
/// The volumes are a closed form, not a build's. Both edges are circles between the flat top and
/// an upright wall, so each round has one section all along: the order-2 section of
/// `docs/generic-blend.md` 2.2 whose area is the circle's, `(1 - PI/4) r^2`. What is taken off
/// under a point of the top is the larger of the two rounds' depths at its distances from the two
/// walls. That depth, integrated over the top, comes off the notched body's exact volume.
/// 0.70.0's volumes agree with it to 3e-5 mm^3.
#[test]
fn a_curvature_round_along_a_notched_rim_and_round_a_notch_takes_its_section_off() {
    // bore?, radius, height, notch radius, notch foot, notches, edges, round, volume
    #[rustfmt::skip]
    let rims = [
        (false, 26.038, 14.766, 8.863, -2.953000000000001, vec![[-15.752022619902958, -20.73285381663763], [1.4771836046573308, -25.996064559816194]], json!([[7.607108784523349, 24.901994698024247, 14.766], [-10.390236903634431, -13.675657281694113, 14.766]]), 3.424, 27_703.486_3),
        (false, 15.275, 18.028, 6.241, 9.014, vec![[-7.605852926091698, -13.246759085401319], [5.522385210533002, -14.241800679214915]], json!([[1.154442018378839, 15.231312767657338, 18.028], [-4.4982831642757715, -7.834449857775157, 18.028]]), 3.76, 11_960.800_8),
        (false, 23.403, 27.205, 8.4, 6.412999999999997, vec![[-16.976761301668265, -16.108692830462033], [0.43657467733077254, -23.39892757267122], [17.565844955866552, -15.464200593191276]], json!([[-0.4365746773307697, 23.39892757267122, 27.205], [-10.883320506299576, -10.32682641265743, 27.205]]), 3.644, 40_107.518_7),
        (true, 29.301, 14.897, 11.452, -2.979000000000001, vec![[26.065974469081404, -13.383332020733718], [26.09061276713509, 13.33523627220033], [4.420926699233032, 28.965565903672733], [-20.92475650477638, 20.51104985649975], [-28.871520835363466, -4.998388305561423], [-12.811637888972788, -26.351670451829744]], json!([[9.27166705401797, -27.795409531781278, 14.897], [36.253597404132094, -18.614072210537568, 14.897]]), 6.225, 143_950.319_5),
    ];
    for (bore, radius, height, notch, foot, notches, edges, round, want) in rims {
        let mut s = Session::default();
        if bore {
            let side = 4.0 * radius;
            run(
                &mut s,
                "solid.box",
                json!({"corner":[-0.5 * side, -0.5 * side, 0], "length":side, "width":side, "height":height, "body_name":"Block"}),
            );
            run(&mut s, "solid.cylinder", json!({"base":[0, 0, -1], "radius":radius, "height":height + 2.0, "operation":"cut", "targets":["Block"]}));
        } else {
            run(&mut s, "solid.cylinder", json!({"base":[0, 0, 0], "radius":radius, "height":height, "body_name":"Block"}));
        }
        for [x, y] in notches {
            run(
                &mut s,
                "solid.cylinder",
                json!({"base":[x, y, foot], "radius":notch, "height":height - foot + 1.0, "operation":"cut", "targets":["Block"]}),
            );
        }
        run(&mut s, "solid.fillet", json!({"edges":edges, "radius":round, "type":"curvature"}));
        let built = volume(&mut s);
        assert!((built - want).abs() < 1e-3, "radius {radius}, round {round}: {built}, closed form {want}");
    }
}

/// #37479: a cylinder's rim with two round notches side by side, a variable fillet of one radius
/// all along what is left of it. The round touches the cylinder's side along its rail and meets
/// the same side at an angle where it ends, past the notch, and slivers of the side along the
/// rail were taken for creases, so it was refused ("lies on the body's boundary away from its
/// creases"). A variable fillet whose radius does not vary is the constant fillet.
#[test]
fn a_variable_fillet_of_one_radius_along_a_twice_notched_rim_is_the_constant_fillet() {
    let volume_with = |fillet: serde_json::Value| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 10, "base": [0, 0, 0], "operation": "new", "body_name": "Block"}));
        for at in [[8.0, 0.0], [4.972879746165315, 6.266615277019867]] {
            run(&mut s, "solid.cylinder", json!({"radius": 3.2, "height": 6, "base": [at[0], at[1], 5], "operation": "cut", "targets": ["Block"]}));
        }
        run(&mut s, "solid.fillet", fillet);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        volume(&mut s)
    };
    let rim = [-7.999934255296356, 0.03243317647002506, 10.0];
    let edges = json!([rim, [4.8, 0, 10]]);
    let constant = volume_with(json!({"edges": edges, "radius": 2}));
    let variable = volume_with(json!({"edges": edges, "type": "variable", "radius": 2, "radius2": 2, "start": rim}));
    println!("constant {constant}, variable {variable}");
    assert!((variable - constant).abs() < 1e-6 * constant, "{variable}, constant {constant}");
}

/// `rim-rounds-past-a-side-boss-0.69.0.sc` was saved by SolidCraft 0.69.0: a 20 x 20 mm cylinder with
/// a side boss whose foot is rounded 4 mm, both of the cylinder's rims rounded 3.9 mm (#36528).
/// 0.69.0 left scraps of the boss's round beside the rims' rounds, each under 0.002 mm² and lying
/// within 0.005 mm of the round that now covers it, so the body rebuilt without them keeps its
/// volume within 0.0001 mm³ for them, and within 0.01 mm³ with the refitted edges. Its faces are
/// not the saved ones, so it opens as saved, says that the body came out differently and keeps it;
/// Undo shows the rebuilt one. The rims then take 3 mm: a larger round takes more, so the volume
/// grows. 3.5 mm and 3.7 mm are still refused
/// and not covered here.
#[test]
fn rim_rounds_past_a_side_boss_saved_by_0_69_0_rebuild_and_take_a_smaller_size() {
    // Opened as a window opens it: shown as saved, and rebuilt when the recheck is settled.
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": fixture("rim-rounds-past-a-side-boss-0.69.0.sc")}));
    let sound = |s: &mut Session, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        let measured = run(s, "inspect.measure", json!({}));
        assert!(measured["body_count"] == 1 && measured["bodies"][0]["closed"] == true, "{when}: {measured}");
        measured["total"]["volume_mm3"].as_f64().unwrap()
    };
    let saved = sound(&mut opened, "shown as saved");
    // Said only when the rebuild ran and was taken: one cut short leaves the saved model and
    // says nothing, and the volumes here are too close to tell the two apart.
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    let kept = sound(&mut opened, "kept as saved");
    assert!((kept - saved).abs() < 1e-6, "{kept}, saved {saved}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = sound(&mut opened, "rebuilt");
    assert!((rebuilt - saved).abs() < 1e-2, "{rebuilt}, saved {saved}");
    let rounds = opened.doc.features.last().map(|f| f.id).unwrap();
    run(&mut opened, "timeline.edit", json!({"feature": rounds, "set": {"radius": "3 mm"}}));
    let smaller = sound(&mut opened, "3 mm");
    assert!(smaller > rebuilt, "3 mm: {smaller}, 3.9 mm: {rebuilt}");
}

/// A disc with two round notches centred on its rim, the notches chamfered 2.045, then a
/// curvature-continuous round of `radius` on what is left of the rim, with the tangent chain or
/// without it (#38216).
fn g2_round_past_two_notches(radius: f64, tangent_chain: bool) -> f64 {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 19.349, "height": 20.024, "operation": "new", "body_name": "Block"}));
    for at in [[-19.279712845018, 1.6359931581910523], [-14.193378920294496, -13.15035344866973]] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [at[0], at[1], -1], "radius": 4.463, "height": 22.024, "operation": "cut", "targets": ["Block"]}),
        );
    }
    let notches = [[-14.832694475731973, 1.2586383871431084, 20.024], [-10.919563729779515, -10.117120338875269, 20.024]];
    run(&mut s, "solid.chamfer", json!({"edges": notches, "distance": 2.045}));
    let rim = [[18.296747786883156, 6.293871735520702, 20.024], [-18.296747786883152, -6.293871735520704, 20.024]];
    run(&mut s, "solid.fillet", json!({"edges": rim, "radius": radius, "type": "curvature", "tangent_chain": tangent_chain}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{radius}, chain {tangent_chain}: {:?}", s.model.results);
    volume(&mut s)
}

/// #38216: the round's rail on the disc's side is deeper than the notches' chamfers, so it runs
/// past them into the notches' walls. With the tangent chain, the default, the disc's seam splits
/// the round into two, and it was refused ("larger than the faces beside its edges allow"); without
/// the chain it built. The volume has no closed form (the G2 section is a spline): it is the one
/// 0.69.0 and 0.70.0 build, which cross-sections of the part integrated on their own match within
/// 0.003. The chain adds no edge that the picks do not blend already, so both ways give one part.
#[test]
fn a_g2_round_wider_than_the_chamfers_of_two_notches_builds() {
    for tangent_chain in [true, false] {
        let v = g2_round_past_two_notches(3.389, tangent_chain);
        assert!((v - 22_065.206_3).abs() < 3e-3, "chain {tangent_chain}: {v}");
    }
    for radius in [2.37, 3.0] {
        let (chain, picks) = (g2_round_past_two_notches(radius, true), g2_round_past_two_notches(radius, false));
        assert!((chain - picks).abs() < 3e-3, "{radius}: {chain}, without the chain {picks}");
    }
}

/// #38216: a round wider than the chamfer of a notch, on a spline side. Released versions build it,
/// and the first fix for the two notches above refused it, as it read the angle between round and
/// side on the whole spline surface. The volume is the one the 0.71.0 release builds.
#[test]
fn a_round_wider_than_a_notchs_chamfer_on_a_spline_side_builds() {
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let points = [
            [12.6259, 6.9078],
            [3.6906, 14.6041],
            [-7.258, 12.4832],
            [-12.0064, 4.1692],
            [-10.6503, -7.2201],
            [-4.1401, -14.3346],
            [6.2512, -12.0032],
            [11.8559, -3.4105],
        ];
        run(&mut s, "sketch.spline.fit_point", json!({"points": points, "periodic": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 23.676, "operation": "new", "body_name": "Block"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [11.8559, -3.4105, -1], "axis": [0, 0, 1], "radius": 1.746, "height": 25.676, "operation": "cut", "targets": ["Block"]}),
        );
        run(&mut s, "solid.chamfer", json!({"edges": [[10.177945502737284, -2.9278151078438164, 23.676]], "distance": 0.433}));
        run(&mut s, "solid.fillet", json!({"radius": 0.6216, "edges": [[12.6259, 6.9078, 23.676]], "tangent_chain": false}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let v = volume(&mut s);
        assert!((v - 13_968.616_885).abs() < 1e-4, "{v}");
    });
}

/// #42547: the supplied seven-arc outline, extruded 30 mm with 7 degree draft,
/// then rounded 2 mm on the rim. This tests the refusal's contract, not a new
/// geometric limit: any distance named must succeed through the same command.
fn leaning_lobed_rim_for_fit() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for (start, through, end) in [
        ([40.0, 0.0], [39.6775, 19.1077], [24.9396, 31.2733]),
        ([24.9396, 31.2733], [9.7996, 42.9346], [-8.9008, 38.9971]),
        ([-8.9008, 38.9971], [-27.4577, 34.4308], [-36.0388, 17.3553]),
        ([-36.0388, 17.3553], [-44.0388, 0.0], [-36.0388, -17.3553]),
        ([-36.0388, -17.3553], [-27.4577, -34.4308], [-8.9008, -38.9971]),
        ([-8.9008, -38.9971], [9.7996, -42.9346], [24.9396, -31.2733]),
        ([24.9396, -31.2733], [39.6775, -19.1077], [40.0, 0.0]),
    ] {
        run(&mut s, "sketch.arc.three_point", json!({"start": start, "through": through, "end": end}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 30, "taper": "7 deg", "operation": "new", "body_name": "Body1"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[42.996, -20.706, 30], [-29.754, -37.311, 30], [-47.722, 0, 30], [10.619, -46.526, 30],
            [42.996, 20.706, 30], [10.619, 46.526, 30], [-29.754, 37.311, 30]], "radius": 2}),
    );
    s
}

/// #42547, with "Certify geometry" on and off, as the application runs a design: with it off, the
/// certified run after a failed fast one named 0.0017 mm, which only builds with the proofs, and
/// the command refused it.
#[test]
fn a_leaning_lobed_rims_chamfer_refusal_only_names_a_distance_the_command_builds() {
    solidcraft_kernel::rigor::following_designs(|| {
        for certify in [true, false] {
            chamfer_refusals_name_what_builds(certify);
        }
    });
}

fn chamfer_refusals_name_what_builds(certify: bool) {
    let mut s = leaning_lobed_rim_for_fit();
    run(&mut s, "document.certify_geometry", json!({"on": certify}));
    assert_eq!(s.doc.certify_geometry, certify);
    let before = s.doc.to_json();
    let edge = [[26.8895, 33.7184, 29.3562]];
    for distance in [0.346, 0.1, 0.01, 0.0017, 0.00176] {
        let outcome = s.execute("solid.chamfer", &json!({"edges": edge, "distance": distance}));
        match outcome {
            Ok(_) => {
                valid_volume(&mut s, "Body1");
                run(&mut s, "edit.undo", json!({}));
            }
            Err(error) => {
                let words = error.to_string();
                // All five inputs lie strictly between 10^-6 and 10^6 mm.
                assert!(!words.contains("must be between"), "{words}");
                assert!(!words.contains("invalid input"), "{words}");
                assert_eq!(s.doc.to_json(), before);
                if let Some(named) = solidcraft_kernel::named_fit(&words) {
                    run(&mut s, "solid.chamfer", json!({"edges": edge, "distance": named}));
                    valid_volume(&mut s, "Body1");
                    run(&mut s, "edit.undo", json!({}));
                }
            }
        }
        assert_eq!(s.doc.to_json(), before);
    }
    // The reported neighbour already builds: switching off chain propagation must
    // keep that success. The fix changes only a refusal's search and its words.
    run(&mut s, "solid.chamfer", json!({"edges": edge, "distance": 0.346, "tangent_chain": false}));
    valid_volume(&mut s, "Body1");
}

/// #43868. A picked face on another body than the picked edges' was looked for on theirs, and
/// refused as gone. A round of radius r takes r²(1 - π/4) off each mm of an edge. Round a whole
/// top face, the four rounds share at each corner the square of the inset r - √(r² - u²), whose
/// integral over the height is r³(5/3 - π/2).
#[test]
fn faces_and_edges_of_different_bodies_round_in_one_fillet() {
    let (length, width, height, r) = (40.0, 20.0, 10.0, 2.0);
    let along = r * r * (1.0 - std::f64::consts::FRAC_PI_4);
    let (one_edge, top) = (length * along, 2.0 * (length + width) * along - 4.0 * r * r * r * (5.0 / 3.0 - std::f64::consts::FRAC_PI_2));
    let (face_a, face_b) = (json!([20, 10, 10]), json!([70, 10, 10]));
    let (edge_a, edge_b, edge_c) = (json!([20, 0, 0]), json!([70, 0, 0]), json!([120, 0, 0]));
    for (faces, edges, gone, body) in [
        (json!([face_a]), json!([edge_a]), [top + one_edge, 0.0, 0.0], Some("A")),
        (json!([face_a]), json!([edge_b]), [top, one_edge, 0.0], None),
        (json!([face_a, face_b]), json!([edge_c]), [top, top, one_edge], None),
        (json!([face_a, face_b]), json!([edge_a]), [top + one_edge, top, 0.0], None),
        (json!([face_a, face_b]), json!([edge_a, edge_c]), [top + one_edge, top, one_edge], None),
    ] {
        let mut s = Session::default();
        for (name, x) in [("A", 0), ("B", 50), ("C", 100)] {
            run(&mut s, "solid.box", json!({"length":length,"width":width,"height":height,"corner":[x,0,0],"operation":"new","body_name":name}));
        }
        run(&mut s, "solid.fillet", json!({"faces":faces,"edges":edges,"radius":r}));
        let solidcraft_doc::FeatureKind::Fillet { body: kept, .. } = &s.doc.features.last().unwrap().kind else { panic!("a fillet") };
        assert_eq!(kept.as_ref().map(|b| b.0.as_str()), body, "{faces} {edges}");
        let state = s.model.state();
        for (name, gone) in ["A", "B", "C"].into_iter().zip(gone) {
            let solid = state.body(name).unwrap();
            assert!(solid.body.validity().is_empty(), "{faces} {edges} {name}: {:?}", solid.body.validity());
            let volume = solid.measure().unwrap().volume;
            assert!((length * width * height - gone - volume).abs() < 1e-3, "{faces} {edges} {name}: {volume}, {gone} gone");
        }
    }
}

/// #43868. Where the picks lie on several bodies the feature keeps none, so an edge that another
/// body has in the same place cannot be told apart: refused, and not rounded on the wrong body.
#[test]
fn a_face_of_another_body_does_not_move_an_edge_to_the_body_it_touches() {
    for (body, face) in [("A", [120, 10, 10]), ("B", [120, 10, 10]), ("B", [20, 10, 10])] {
        let mut s = Session::default();
        for (name, x) in [("A", 0), ("B", 40), ("C", 100)] {
            run(&mut s, "solid.box", json!({"length":40,"width":20,"height":10,"corner":[x,0,0],"operation":"new","body_name":name}));
        }
        let picks = json!({"faces":[face],"edges":[{"point":[40,0,5],"body":body}],"radius":2});
        let refusal = s.execute("solid.fillet", &picks).unwrap_err().to_string();
        assert!(refusal.contains("the picks lie on 2 bodies"), "{body} {face:?}: {refusal}");
        run(&mut s, "solid.fillet", json!({"edges":[{"point":[40,0,5],"body":body}],"radius":2}));
        let state = s.model.state();
        let gone = 10.0 * 4.0 * (1.0 - std::f64::consts::FRAC_PI_4);
        let volume = state.body(body).unwrap().measure().unwrap().volume;
        assert!((8000.0 - gone - volume).abs() < 1e-3, "{body}: {volume}");
    }
}

/// #43868. The same for the face: parts B and A are modelled in the same place in their own
/// components, or touch where the face is picked, so without a body it could be the other's.
#[test]
fn a_face_that_two_bodies_have_in_one_place_is_refused_beside_an_edge_of_another() {
    let block = |s: &mut Session, name: &str, x: i32, y: i32| {
        run(s, "solid.box", json!({"length":40,"width":20,"height":10,"corner":[x,y,0],"operation":"new","body_name":name}));
    };
    let refused = |s: &mut Session, face: Value| {
        let picks = json!({"faces":[face],"edges":[[120,50,0]],"radius":2});
        let refusal = s.execute("solid.fillet", &picks).unwrap_err().to_string();
        assert!(refusal.contains("A and B each have a face at"), "{refusal}");
    };
    let mut placed = Session::default();
    for name in ["A", "B"] {
        run(&mut placed, "component.create", json!({"name":format!("Part {name}"),"grounded":false}));
        block(&mut placed, name, 0, 0);
        run(&mut placed, "component.activate", json!({"component":"root"}));
    }
    run(&mut placed, "occurrence.move", json!({"occurrence":"Part B:1","translate":[50,0,0]}));
    run(&mut placed, "component.capture_position", json!({}));
    block(&mut placed, "C", 100, 50);
    refused(&mut placed, json!([70, 10, 10]));
    // Both tops are one point in their own frames, and each keeps the name it has on its own part. The
    // edge is saved as a point only, and the second part has one in the same place.
    let tops = json!({"faces":[[20,10,10],[70,10,10]],"edges":[[20,0,0]],"radius":2});
    let refusal = placed.execute("solid.fillet", &tops).unwrap_err().to_string();
    assert!(refusal.contains("B has an edge in the same place in its own component"), "{refusal}");

    let mut touching = Session::default();
    block(&mut touching, "A", 0, 0);
    block(&mut touching, "B", 40, 0);
    block(&mut touching, "C", 100, 50);
    refused(&mut touching, json!([40, 10, 5]));
}

/// #43868. A face given by its name is that body's, also where another body touches it, before it
/// or after it in the model: beside edges of other bodies, and on its own, where the body that was
/// touched first was rounded instead without a word. The volumes are those of
/// [`faces_and_edges_of_different_bodies_round_in_one_fillet`], round an end of 20 x 10 and round
/// faces of 20 x 20.
#[test]
fn a_named_face_is_rounded_on_its_own_body_beside_one_that_touches_it() {
    let block = |s: &mut Session, name: &str, size: [i32; 3], corner: [i32; 3]| {
        run(s, "solid.box", json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name}));
    };
    let along = |r: f64| r * r * (1.0 - std::f64::consts::FRAC_PI_4);
    let round_a_face = |a: f64, b: f64, r: f64| 2.0 * (a + b) * along(r) - 4.0 * r * r * r * (5.0 / 3.0 - std::f64::consts::FRAC_PI_2);
    let lost = |s: &Session, name: &str, whole: f64| {
        let state = s.model.state();
        let solid = state.body(name).unwrap();
        assert!(solid.body.validity().is_empty(), "{name}: {:?}", solid.body.validity());
        whole - solid.measure().unwrap().volume
    };
    for (c, name) in [(100, "F3:+x"), (180, "F3:-x")] {
        let mut s = Session::default();
        for (body, x) in [("A", 0), ("B", 50), ("C", c), ("D", 140)] {
            block(&mut s, body, [40, 20, 10], [x, 0, 0]);
        }
        run(&mut s, "solid.fillet", json!({"faces":[name],"edges":[[20,0,0],[70,0,0]],"radius":2}));
        for (body, gone) in [("A", 40.0 * along(2.0)), ("B", 40.0 * along(2.0)), ("C", round_a_face(20.0, 10.0, 2.0)), ("D", 0.0)] {
            let lost = lost(&s, body, 8000.0);
            assert!((lost - gone).abs() < 1e-3, "{name} {body}: {lost} for {gone}");
        }
    }
    let face = round_a_face(20.0, 20.0, 0.5);
    for (faces, gone) in [(json!(["F2:-z"]), [0.0, face]), (json!(["F1:+z"]), [face, 0.0]), (json!(["F1:+z", "F2:-z"]), [face, face])] {
        let mut s = Session::default();
        block(&mut s, "A", [20, 20, 2], [0, 0, 0]);
        block(&mut s, "B", [20, 20, 8], [0, 0, 2]);
        run(&mut s, "solid.fillet", json!({"faces":faces,"radius":0.5}));
        for ((body, whole), gone) in [("A", 800.0), ("B", 3200.0)].into_iter().zip(gone) {
            let lost = lost(&s, body, whole);
            assert!((lost - gone).abs() < 1e-3, "{faces} {body}: {lost} for {gone}");
        }
        // An edit finds the same faces again: one that leaves them alone, and the two that send
        // the saved points back, as the Fillet window does.
        let (id, points) = s.doc.features.last().map(|f| (f.id, f.kind.face_points())).unwrap();
        let points: Vec<[f64; 3]> = points.iter().map(|p| [p.x, p.y, p.z]).collect();
        for (edit, picks) in [
            ("timeline.edit", json!({"feature":id,"set":{"radius":"0.4 mm"}})),
            ("timeline.edit", json!({"feature":id,"set":{"faces":points}})),
            ("timeline.redefine", json!({"feature":id,"command":"solid.fillet","params":{"faces":points,"radius":0.4}})),
        ] {
            run(&mut s, edit, picks.clone());
            for ((body, whole), gone) in [("A", 800.0), ("B", 3200.0)].into_iter().zip(gone) {
                let (lost, gone) = (lost(&s, body, whole), if gone > 0.0 { round_a_face(20.0, 20.0, 0.4) } else { 0.0 });
                assert!((lost - gone).abs() < 1e-3, "{faces} {body}, {edit} {picks}: {lost} for {gone}");
            }
        }
    }
}

/// #42253: the reported 60 x 40 x 30 part, R5 upright corner and R > 5 top round.
/// Volumes are integrals of exact horizontal sections, not a kernel run's output.
/// Write s=sin(a), c=cos(a), t=tan(a), b=30t, q=b+R(1-s)/c,
/// h=R(1-s), d=c/sqrt(1+s*s), theta=acos(s*s), E=25(1-theta/(2d)).
/// Before the top round, Vd=72000-45000t+9000t*t-30E.
/// At depth x below the top, D=sqrt(2Rx-x*x), l=q-D, and
/// lambda=(D-t*x)/(R(1-s)/c). For 0 <= x <= h the remaining section is
/// (60-l)(40-l)-E*lambda*lambda; below it the drafted section is unchanged.
/// The antiderivatives needed are J=int(D)=R*R*(acos(s)-s*c)/2,
/// K=int(D*D)=R*h*h-h*h*h/3, M=int(x*D)=R*J-R*R*R*c*c*c/3,
/// I=int(lambda*lambda)=(K-2tM+t*t*h*h*h/3)/(R(1-s)/c)^2.
/// Thus V=Vd-100*(q*h-J-b*h+t*h*h/2)
/// +(q*q*h-2qJ+K-b*b*h+b*t*h*h-t*t*h*h*h/3)+E*(h-I).
/// Between straight walls (a=0) the corner is the rolling ball's own surface since #42251, not the
/// conic patch these sections describe. V0-(1-pi/4)*R^2*(100-2R)-c is the volume there, with V0 the
/// block with its upright round and c=ball_corner(pi/2, 5, R) of solidcore-ops tests/blend.rs:
/// 61.0733 for R6 and 155.7701 for R8.
/// The ball C=(q,q,30-R) stands R from the top and both drafted walls. Let O be
/// the upright round's axis point on the top and n0,n1 its inward wall normals.
/// Then n0.(C-O)=n1.(C-O)=R-5. Every intermediate cylinder tangent normal is
/// n=(alpha*n0+beta*n1)/|alpha*n0+beta*n1| with alpha,beta >= 0. Its plane's
/// distance from C is 5+(R-5)*(alpha+beta)/|alpha*n0+beta*n1| >= R by the
/// triangle inequality. Thus the ball fits the whole rounded corner for either
/// draft sign; it need not touch the original R5 cylinder. At -2 degrees, R8,
/// h=8*(1-sin(-2 degrees)) is about 8.279 mm, below the 30 mm wall height;
/// q+R is below 40 mm and the ball's bottom is z=14, clearing the other faces.
/// Each orientation pairs the working straight neighbors with the drafted cases.
/// The outward R8 row also requires the cylinder to cover the seam's axial turn.
/// With Vx=30t+5c, A=(q-Vx)/(q-30t), B=t*(1-A), the seam's plane is
/// x=Vx+A*(y-30t)+B*(z-30). Its minimum x on the flanking circle is
/// q-R*B-R*sqrt(A*A+B*B)=4.2261628763, behind Ux=4.2384469445.
/// Without the domain extension the bridge is accepted, then disarmed when the
/// lift clamps that interior excursion to its end section. Each orientation fails
/// at the outward row; its six preceding working neighbors must stay unchanged.
fn check_top_round_over_drafted_corner(x_sign: f64, y_sign: f64) {
    for (angle, radius, want) in [
        (0.0, 6.0, 71_098.116_698_515_8),
        (0.0, 8.0, 70_529.579_078_896_2),
        (2.0, 6.0, 69_609.817_694_883_3),
        (2.0, 5.1, 69_794.861_720_017_3),
        (2.0, 8.0, 69_095.394_908_915_3),
        (0.5, 6.0, 70_724.532_172_057_3),
        (-2.0, 8.0, 71_973.638_022_600_7),
    ] {
        let mut s = Session::default();
        let x0 = if x_sign < 0.0 { -60.0 } else { 0.0 };
        let y0 = if y_sign < 0.0 { -40.0 } else { 0.0 };
        run(&mut s, "solid.box", json!({"corner":[x0,y0,0],"length":60,"width":40,"height":30,"operation":"new","body_name":"Block"}));
        run(&mut s, "solid.fillet", json!({"edges":[[0,0,15]],"radius":5}));
        if angle != 0.0 {
            run(
                &mut s,
                "solid.draft",
                json!({"body":"Block","faces":[[30.0*x_sign,0,15],[0,20.0*y_sign,15]],"angle":angle,"neutral":{"origin":[0,0,0],"normal":[0,0,1]}}),
            );
        }
        s.execute("solid.fillet", &json!({"edges":[[30.0*x_sign,0,30]],"radius":radius}))
            .unwrap_or_else(|error| panic!("top round: draft {angle}, R{radius}, signs {x_sign},{y_sign}: {error}"));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-4, "draft {angle}, R{radius}, signs {x_sign},{y_sign}: {got}, exact {want}");
    }
}

#[test]
fn larger_top_round_over_drafted_corner_keeps_straight_neighbors() {
    check_top_round_over_drafted_corner(1.0, 1.0);
}

#[test]
fn larger_top_round_over_mirrored_drafted_corner_keeps_straight_neighbors() {
    check_top_round_over_drafted_corner(-1.0, 1.0);
}

#[test]
fn larger_top_round_over_turned_drafted_corner_keeps_straight_neighbors() {
    check_top_round_over_drafted_corner(-1.0, -1.0);
}
