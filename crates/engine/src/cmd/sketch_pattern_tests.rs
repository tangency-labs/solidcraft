use super::*;
use cad_geom::det::DetMath;
use solidcraft_derive::json;

fn point(sk: &solidcraft_sketch::Sketch, id: &str) -> Vec2 {
    sk.point(sk.resolve_point(id).unwrap()).unwrap()
}

#[test]
fn circular_centered_six_holes_span_ninety_degrees_and_flip_about_the_original() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[20,0],"radius":1,"id":"seed"}));
    let out = run(&mut s, "sketch.pattern.circular", json!({"entities":["seed"],"center":[0,0],"count":6,"angle":90,"alignment":"center"}));
    let copies = ids(&out["curves"]);
    let check = |s: &Session, angles: &[f64], seed: Vec2, center: Vec2| {
        assert!(point(&sketch(s), "seed.center").dist(seed) < 1e-6);
        for (id, angle) in copies.iter().zip(angles) {
            let (sin, cos) = angle.to_radians().det_sin_cos();
            let d = seed - center;
            let expected = center + Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos);
            assert!(point(&sketch(s), &format!("{id}.center")).dist(expected) < 1e-6, "angle {angle}");
        }
        check_relations(s);
    };
    check(&s, &[18., -18., 36., -36., 54.], Vec2::new(20., 0.), Vec2::ZERO);
    let before = s.doc.to_json();
    let flipped = run(&mut s, "sketch.pattern.circular", json!({"pattern":out["pattern"],"reversed":true}));
    assert_eq!(ids(&flipped["curves"]), copies);
    check(&s, &[-18., 18., -36., 36., -54.], Vec2::new(20., 0.), Vec2::ZERO);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    let mut s = Session { doc: solidcraft_doc::format::read(&s.doc.to_json()).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
    s.refresh();
    // Omitting placement settings must retain them after reopening.
    run(&mut s, "sketch.pattern.circular", json!({"pattern":out["pattern"],"angle":90}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":[out["center"]]}));
    run(&mut s, "sketch.drag", json!({"entity":"seed.center","from":[20,0],"to":[25,2]}));
    check(&s, &[-18., 18., -36., 36., -54.], Vec2::new(25., 2.), Vec2::ZERO);
    run(&mut s, "sketch.constraint.fix", json!({"entities":["seed"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":[out["center"]],"fixed":false}));
    run(&mut s, "sketch.drag", json!({"entity":out["center"],"from":[0,0],"to":[2,3]}));
    check(&s, &[-18., 18., -36., 36., -54.], Vec2::new(25., 2.), Vec2::new(2., 3.));
}

#[test]
fn circular_alignment_handles_odd_arcs_one_sided_rotation_and_full_turns() {
    for (count, angle, alignment, reversed, expected) in [
        (5, 90., "center", false, vec![22.5_f64, -22.5, 45., -45.]),
        (3, 90., "right", false, vec![45., 90.]),
        (3, 90., "right", true, vec![-45., -90.]),
        (3, 90., "left", false, vec![-45., -90.]),
        (3, -90., "center", true, vec![45., -45.]),
        (6, 360., "center", false, vec![60., -60., 120., -120., 180.]),
        (6, 360., "center", true, vec![-60., 60., -120., 120., -180.]),
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center":[20,0],"radius":1,"id":"seed"}));
        let out = run(
            &mut s,
            "sketch.pattern.circular",
            json!({"entities":["seed"],"center":[0,0],"count":count,"angle":angle,"alignment":alignment,"reversed":reversed}),
        );
        let mut positions = vec![Vec2::new(20., 0.)];
        for (id, a) in ids(&out["curves"]).iter().zip(expected) {
            let pos = point(&sketch(&s), &format!("{id}.center"));
            let (sin, cos) = a.to_radians().det_sin_cos();
            assert!(pos.dist(Vec2::new(20. * cos, 20. * sin)) < 1e-6);
            assert!(positions.iter().all(|p| pos.dist(*p) > 1.));
            positions.push(pos);
        }
        assert_eq!(positions.len(), count);
        check_relations(&s);
    }
}

#[test]
fn circular_invalid_alignment_and_flip_roll_back_and_old_saved_defaults_still_load() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[20,0],"radius":1,"id":"seed"}));
    let out = run(&mut s, "sketch.pattern.circular", json!({"entities":["seed"],"center":[0,0],"count":3,"angle":90}));
    let before = s.doc.to_json();
    for extra in [json!({"reversed":"true"}), json!({"reversed":null}), json!({"alignment":"unknown"}), json!({"alignment":null})] {
        let mut params = json!({"pattern":out["pattern"]});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        assert!(s.execute("sketch.pattern.circular", &params).is_err(), "{extra}");
        assert_eq!(s.doc.to_json(), before);
    }
    let mut saved: Value = serde_json::from_str(&before).unwrap();
    let kind = saved["features"][0]["sketch"]["patterns"][0]["kind"].as_object_mut().unwrap();
    kind.remove("alignment");
    kind.remove("reversed");
    let mut reopened =
        Session { doc: solidcraft_doc::format::read(&saved.to_string()).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
    reopened.refresh();
    run(&mut reopened, "sketch.pattern.circular", json!({"pattern":out["pattern"],"count":3}));
    assert!(point(&sketch(&reopened), &format!("{}.center", out["curves"][1].as_str().unwrap())).dist(Vec2::new(0., 20.)) < 1e-6);
}

#[test]
fn centered_two_direction_grid_keeps_original_fixed_and_follows_live_guides_after_reopen() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[5,5],"radius":2,"id":"seed"}));
    run(&mut s, "sketch.line", json!({"points":[[0,-10],[10,-10]],"ids":["guide1"]}));
    run(&mut s, "sketch.line", json!({"points":[[0,-30],[6,-22]],"ids":["guide2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["guide1","guide2"]}));
    let out = run(
        &mut s,
        "sketch.pattern.rectangular",
        json!({
            "entities":["seed"],"direction":"guide1","direction2":"guide2",
            "count":3,"spacing":20,"count2":3,"spacing2":10,"alignment":"center","alignment2":"center"
        }),
    );
    let expected = [(11., 13.), (-1., -3.), (25., 5.), (31., 13.), (19., -3.), (-15., 5.), (-9., 13.), (-21., -3.)];
    for (curve, (x, y)) in out["curves"].as_array().unwrap().iter().zip(expected) {
        assert!(point(&sketch(&s), &format!("{}.center", curve.as_str().unwrap())).dist(Vec2::new(x, y)) < 1e-6);
    }
    assert!(point(&sketch(&s), "seed.center").dist(Vec2::new(5., 5.)) < 1e-6);
    run(&mut s, "sketch.drag", json!({"entity":"seed.center","from":[5,5],"to":[7,8]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["seed"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["guide2"],"fixed":false}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["guide2.start"]}));
    run(&mut s, "sketch.drag", json!({"entity":"guide2.end","from":[6,-22],"to":[8,-24]}));
    check_relations(&s);
    let far = out["curves"][7].as_str().unwrap();
    assert!(point(&sketch(&s), &format!("{far}.center")).dist(Vec2::new(-21., 2.)) < 1e-6);
    let saved = s.doc.to_json();
    let mut s = Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
    s.refresh();
    let before = s.doc.to_json();
    let edited = run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"alignment":"left","alignment2":"right","count":4}));
    assert_eq!(edited["curves"][7], far);
    assert!(point(&sketch(&s), &format!("{far}.center")).dist(Vec2::new(-17., 20.)) < 1e-6);
    check_relations(&s);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn left_and_right_alignments_are_independent_and_invalid_alignment_values_roll_back() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[5,5],"radius":2,"id":"seed"}));
    let out = run(
        &mut s,
        "sketch.pattern.rectangular",
        json!({
            "entities":["seed"],"count":3,"spacing":20,"count2":2,"spacing2":10,"alignment":"left","alignment2":"right"
        }),
    );
    let far = out["curves"][4].as_str().unwrap();
    assert!(point(&sketch(&s), &format!("{far}.center")).dist(Vec2::new(-35., 15.)) < 1e-6);
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"alignment":"right","alignment2":"left"}));
    assert!(point(&sketch(&s), &format!("{far}.center")).dist(Vec2::new(45., -5.)) < 1e-6);
    let before = s.doc.to_json();
    for extra in [json!({"reversed":"true"}), json!({"reversed2":null}), json!({"alignment":"unknown"}), json!({"alignment2":null})] {
        let mut params = json!({"pattern":out["pattern"]});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        assert!(s.execute("sketch.pattern.rectangular", &params).is_err(), "{extra}");
        assert_eq!(s.doc.to_json(), before);
    }
    let mut broken: Value = serde_json::from_str(&before).unwrap();
    broken["features"][0]["sketch"]["patterns"][0]["kind"]["reversed2"] = json!("true");
    assert!(solidcraft_doc::format::read(&broken.to_string()).is_err());
}

#[test]
fn even_centered_totals_flip_the_extra_side_independently_and_remain_associative() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[5,5],"radius":2,"id":"seed"}));
    run(&mut s, "sketch.line", json!({"points":[[0,-10],[10,-10]],"ids":["guide1"]}));
    run(&mut s, "sketch.line", json!({"points":[[0,-30],[6,-22]],"ids":["guide2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["guide1","guide2"]}));
    let out = run(
        &mut s,
        "sketch.pattern.rectangular",
        json!({
            "entities":["seed"],"direction":"guide1","direction2":"guide2",
            "count":4,"spacing":20,"count2":2,"spacing2":10,"alignment":"center","alignment2":"center"
        }),
    );
    let copy_ids = ids(&out["curves"]);
    let expected = [(11., 13.), (25., 5.), (31., 13.), (-15., 5.), (-9., 13.), (45., 5.), (51., 13.)];
    for (id, (x, y)) in copy_ids.iter().zip(expected) {
        assert!(point(&sketch(&s), &format!("{id}.center")).dist(Vec2::new(x, y)) < 1e-6);
    }
    let before = s.doc.to_json();
    let flipped = run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"reversed":true}));
    assert_eq!(ids(&flipped["curves"]), copy_ids);
    assert!(point(&sketch(&s), &format!("{}.center", copy_ids[6])).dist(Vec2::new(-29., 13.)) < 1e-6);
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"reversed2":true}));
    assert!(point(&sketch(&s), &format!("{}.center", copy_ids[6])).dist(Vec2::new(-41., -3.)) < 1e-6);
    assert!(point(&sketch(&s), "seed.center").dist(Vec2::new(5., 5.)) < 1e-6);
    check_relations(&s);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    let mut s = Session { doc: solidcraft_doc::format::read(&s.doc.to_json()).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
    s.refresh();
    run(&mut s, "sketch.drag", json!({"entity":"seed.center","from":[5,5],"to":[7,8]}));
    assert!(point(&sketch(&s), &format!("{}.center", copy_ids[6])).dist(Vec2::new(-39., 0.)) < 1e-6);
    run(&mut s, "sketch.constraint.fix", json!({"entities":["seed"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["guide2"],"fixed":false}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["guide2.start"]}));
    run(&mut s, "sketch.drag", json!({"entity":"guide2.end","from":[6,-22],"to":[8,-24]}));
    assert!(point(&sketch(&s), &format!("{}.center", copy_ids[6])).dist(Vec2::new(-41., 2.)) < 1e-6);
    let edited = run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"spacing":10}));
    assert_eq!(ids(&edited["curves"]), copy_ids);
    assert!(point(&sketch(&s), &format!("{}.center", copy_ids[6])).dist(Vec2::new(-21., 2.)) < 1e-6);
    check_relations(&s);
}

#[test]
fn two_picked_pattern_lines_remain_live_through_drag_reopen_and_edit() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,5],[15,5]],"ids":["seed"]}));
    run(&mut s, "sketch.line", json!({"points":[[0,-20],[10,-20]],"ids":["dir1"]}));
    run(&mut s, "sketch.line", json!({"points":[[0,-40],[6,-32]],"ids":["dir2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["seed","dir1.start","dir2.start"]}));
    let out = run(
        &mut s,
        "sketch.pattern.rectangular",
        json!({"entities":["seed"],"direction":"dir1","direction2":"dir2","count":3,"spacing":20,"count2":2,"spacing2":10}),
    );
    let copy = out["curves"][0].as_str().unwrap();
    let far = out["curves"][4].as_str().unwrap();
    assert!(point(&sketch(&s), &format!("{copy}.start")).dist(Vec2::new(16.0, 13.0)) < 1e-6);
    assert!(point(&sketch(&s), &format!("{far}.start")).dist(Vec2::new(56.0, 13.0)) < 1e-6);
    run(&mut s, "sketch.drag", json!({"entity":"dir2.end","from":[6,-32],"to":[8,-34]}));
    check_relations(&s);
    assert!(point(&sketch(&s), &format!("{copy}.start")).dist(Vec2::new(18.0, 11.0)) < 1e-6);
    let saved = s.doc.to_json();
    let mut s = Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
    s.refresh();
    let edited = run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"count":4,"spacing2":-10}));
    assert_eq!(edited["curves"][0], copy);
    assert!(point(&sketch(&s), &format!("{copy}.start")).dist(Vec2::new(2.0, -1.0)) < 1e-6);
    run(&mut s, "sketch.constraint.fix", json!({"entities":["dir2"]}));
    run(&mut s, "sketch.drag", json!({"entity":"dir1.end","from":[10,-20],"to":[0,-10]}));
    check_relations(&s);
    assert!(point(&sketch(&s), &format!("{far}.start")).dist(Vec2::new(2.0, 39.0)) < 1e-6);
    let before = s.doc.to_json();
    run(&mut s, "sketch.delete", json!({"entities":["dir2"]}));
    assert!(sketch(&s).patterns.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn mirror_and_both_patterns_keep_selected_line_chains_driven_by_the_source() {
    for mode in [0, 1, 2] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[10,0],[15,0],[15,5]],"ids":["l1","l2"]}));
        run(&mut s, "sketch.line", json!({"points":[[0,-20],[0,20]],"ids":["axis"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities":["axis"]}));
        let (cmd, params) = match mode {
            0 => ("sketch.mirror", json!({"entities":["l1","l2"],"line":"axis"})),
            1 => (
                "sketch.pattern.rectangular",
                json!({"entities":["l1","l2"],"dir":[1,0],"dir2":[0.6,0.8],"count":2,"spacing":30,"count2":2,"spacing2":10}),
            ),
            _ => ("sketch.pattern.circular", json!({"entities":["l1","l2"],"center":"origin","count":4})),
        };
        let out = run(&mut s, cmd, params);
        run(&mut s, "sketch.drag", json!({"entity":"l1.end","from":[15,0],"to":[18,2]}));
        check_relations(&s);
        let sk = sketch(&s);
        let original = point(&sk, "l1.end");
        assert!(original.dist(Vec2::new(18.0, 2.0)) < 1e-6);
        let expected = match mode {
            0 => Vec2::new(-original.x, original.y),
            1 => original + Vec2::new(6.0, 8.0),
            _ => Vec2::new(-original.y, original.x),
        };
        let a = out["curves"][0].as_str().unwrap();
        let b = out["curves"][1].as_str().unwrap();
        // Reflection reverses each curve's traversal; the shared corner is still one point.
        let (end, start) = if mode == 0 { ("start", "end") } else { ("end", "start") };
        assert!(point(&sk, &format!("{a}.{end}")).dist(expected) < 1e-6, "{cmd}");
        assert_eq!(sk.resolve_point(&format!("{a}.{end}")), sk.resolve_point(&format!("{b}.{start}")));
    }
}

#[test]
fn malformed_two_direction_patterns_roll_back_and_saved_references_are_validated() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]],"ids":["seed"]}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":2,"id":"circle"}));
    let before = s.doc.to_json();
    for extra in [
        json!({"dir2":[0,0]}),
        json!({"dir2":[1e308,1e308]}),
        json!({"direction2":"missing"}),
        json!({"direction":"circle"}),
        json!({"direction2":42}),
    ] {
        let mut params = json!({"entities":["seed"],"count":2,"spacing":10,"count2":2});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        assert!(s.execute("sketch.pattern.rectangular", &params).is_err(), "{extra}");
        assert_eq!(s.doc.to_json(), before);
    }
    run(&mut s, "sketch.pattern.rectangular", json!({"entities":["seed"],"direction":"seed","count":2,"spacing":10}));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for invalid in [json!([[usize::MAX, [10, 0]], null]), json!([[0, [1e308, 0]], null])] {
        let mut broken = saved.clone();
        let constraint =
            broken["features"][0]["sketch"]["constraints"].as_array_mut().unwrap().iter_mut().find(|c| c["type"] == "pattern_point").unwrap();
        constraint["directions"] = invalid;
        assert!(solidcraft_doc::format::read(&broken.to_string()).is_err());
    }
}

#[test]
fn mirrored_chain_endpoints_on_the_axis_remain_on_it_during_source_edits() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,5],[10,5],[10,15],[0,15]],"ids":["a","b","c"]}));
    run(&mut s, "sketch.line", json!({"points":[[0,-10],[0,30]],"ids":["axis"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["axis"]}));
    let out = run(&mut s, "sketch.mirror", json!({"entities":["a","b","c"],"line":"axis"}));
    let copy = out["curves"][0].as_str().unwrap();
    assert_eq!(sketch(&s).resolve_point("a.start"), sketch(&s).resolve_point(&format!("{copy}.end")));
    run(&mut s, "sketch.drag", json!({"entity":"a.start","from":[0,5],"to":[4,8]}));
    assert!(point(&sketch(&s), "a.start").x.abs() < 1e-6);
    run(&mut s, "sketch.drag", json!({"entity":"b.start","from":[10,5],"to":[13,8]}));
    let original = point(&sketch(&s), "b.start");
    assert!(point(&sketch(&s), &format!("{copy}.start")).dist(Vec2::new(-original.x, original.y)) < 1e-6);
    check_relations(&s);
}

fn check_relations(s: &Session) {
    let sk = sketch(s);
    for (i, constraint) in sk.constraints.iter().enumerate() {
        assert!(solidcraft_sketch::constraint_residual(&sk, i).is_some_and(|r| r < 1e-6), "{} {:?}", constraint.id, constraint.kind);
    }
}

#[test]
fn default_second_direction_follows_the_first_line_and_legacy_vectors_keep_their_grid() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[5,5],"radius":2,"id":"seed"}));
    run(&mut s, "sketch.line", json!({"points":[[0,-10],[10,-10]],"ids":["guide"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities":["seed","guide.start"]}));
    let out =
        run(&mut s, "sketch.pattern.rectangular", json!({"entities":["seed"],"direction":"guide","count":2,"spacing":10,"count2":2,"spacing2":20}));
    run(&mut s, "sketch.drag", json!({"entity":"guide.end","from":[10,-10],"to":[0,0]}));
    let far = out["curves"][2].as_str().unwrap();
    assert!(point(&sketch(&s), &format!("{far}.center")).dist(Vec2::new(-15.0, 15.0)) < 1e-6);
    check_relations(&s);

    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[5,5],"radius":2,"id":"seed"}));
    run(&mut s, "sketch.pattern.rectangular", json!({"entities":["seed"],"dir":[0,1],"count":2,"spacing":10,"count2":2,"spacing2":20}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["format"] = json!("solidcraft/21");
    let sk = &mut saved["features"][0]["sketch"];
    for c in sk["constraints"].as_array_mut().unwrap() {
        c.as_object_mut().unwrap().remove("directions");
    }
    let settings = sk["patterns"][0]["kind"].as_object_mut().unwrap();
    for key in ["dir2", "direction", "direction2", "alignment", "alignment2", "reversed", "reversed2"] {
        settings.remove(key);
    }
    let doc = solidcraft_doc::format::read(&saved.to_string()).unwrap();
    let sk = doc.sketch(s.active_sketch.unwrap()).unwrap();
    assert!(point(sk, "c3.center").dist(Vec2::new(-15.0, 15.0)) < 1e-6);
    assert_eq!(doc.format, solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT));
}

#[test]
fn circular_pattern_keeps_seed_copy_and_center_related_during_drags() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]],"ids":["l1"]}));
    let out = run(&mut s, "sketch.pattern.circular", json!({"entities":["l1"],"center":"origin","count":4}));
    assert_eq!(out["sketch"]["dof"], 4);
    assert_eq!(ids(&out["created"]["constraints"]).len(), 6);
    run(&mut s, "sketch.drag", json!({"entity":"l2.start","from":[0,10],"to":[5,13]}));
    check_relations(&s);
    let sk = sketch(&s);
    assert!(point(&sk, "l1.start").dist(Vec2::new(13.0, -5.0)) < 1e-6);
    assert!(point(&sk, "l3.start").dist(Vec2::new(-13.0, 5.0)) < 1e-6);
    run(&mut s, "sketch.drag", json!({"entity":"l1.end","from":[20,0],"to":[24,3]}));
    check_relations(&s);
    assert!(point(&sketch(&s), "l2.end").dist(Vec2::new(-3.0, 24.0)) < 1e-6);
}

#[test]
fn constrained_seed_prevents_independent_copy_motion() {
    for (cmd, params) in [
        ("sketch.pattern.circular", json!({"entities":["l1"],"center":"origin","count":4})),
        ("sketch.pattern.rectangular", json!({"entities":["l1"],"count":4,"spacing":10})),
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]],"ids":["l1"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities":["l1"]}));
        let out = run(&mut s, cmd, params);
        assert_eq!(out["sketch"]["dof"], 0);
        let before = point(&sketch(&s), "l2.start");
        run(&mut s, "sketch.drag", json!({"entity":"l2.start","from":before,"to":[7,17]}));
        assert!(point(&sketch(&s), "l2.start").dist(before) < 1e-6);
        check_relations(&s);
    }
}

#[test]
fn circular_center_reference_follows_a_moved_circle_and_empty_space_center_is_constrainable() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[3,4],"radius":2,"id":"c1"}));
    run(&mut s, "sketch.line", json!({"points":[[13,4],[23,4]],"ids":["l1"]}));
    run(&mut s, "sketch.pattern.circular", json!({"entities":["l1"],"center":"c1.center","count":3,"angle":-180}));
    run(&mut s, "sketch.drag", json!({"entity":"c1.center","from":[3,4],"to":[8,9]}));
    check_relations(&s);
    let center = point(&sketch(&s), "c1.center");
    assert!(center.dist(Vec2::new(8.0, 9.0)) < 1e-6);
    let out = run(&mut s, "sketch.pattern.circular", json!({"entities":["l1"],"center":[8,9],"count":2}));
    let center_id = out["center"].as_str().unwrap();
    run(&mut s, "sketch.constraint.coincident", json!({"a":center_id,"b":"c1.center"}));
    check_relations(&s);
}

#[test]
fn rectangular_pattern_preserves_signed_two_axis_offsets_and_circle_radii() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[10,5],"radius":2,"id":"c1"}));
    let out = run(&mut s, "sketch.pattern.rectangular", json!({"entities":["c1"],"dir":[0,1],"count":3,"spacing":-8,"count2":2,"spacing2":6}));
    assert_eq!(out["sketch"]["dof"], 3);
    run(&mut s, "sketch.drag", json!({"entity":"c1.center","from":[10,5],"to":[12,7]}));
    run(&mut s, "sketch.drag", json!({"entity":"c1","from":[14,7],"to":[16,7]}));
    check_relations(&s);
    let sk = sketch(&s);
    for id in ids(&out["curves"]) {
        assert!(close(sk.radius(sk.curve_index(&id).unwrap()).unwrap(), 4.0));
    }
    assert!(point(&sk, "c2.center").dist(Vec2::new(6.0, 7.0)) < 1e-6);
    assert!(point(&sk, "c6.center").dist(Vec2::new(6.0, -9.0)) < 1e-6);
}

#[test]
fn pattern_edits_retain_surviving_ids_and_work_after_undo_and_reopen() {
    for circular in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]],"ids":["l1"]}));
        let cmd = if circular { "sketch.pattern.circular" } else { "sketch.pattern.rectangular" };
        let params =
            if circular { json!({"entities":["l1"],"center":"origin","count":4}) } else { json!({"entities":["l1"],"count":4,"spacing":10}) };
        let original = run(&mut s, cmd, params);
        let pattern = original["pattern"].as_str().unwrap();
        let before = s.doc.to_json();
        let shrunk = run(&mut s, cmd, json!({"pattern":pattern,"count":2}));
        assert_eq!(ids(&shrunk["curves"]), vec!["l2"]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        let mut reopened =
            Session { doc: solidcraft_doc::format::read(&s.doc.to_json()).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
        reopened.refresh();
        let grown = run(&mut reopened, cmd, json!({"pattern":pattern,"count":5,"spacing":12,"angle":-180}));
        assert_eq!(ids(&grown["curves"])[0], "l2");
        assert_eq!(ids(&grown["curves"]).len(), 4);
        assert!(!ids(&grown["curves"]).contains(&"l3".to_string()));
        check_relations(&reopened);
        let sk = sketch(&reopened);
        let expected = if circular { Vec2::new(10.0 / 2.0_f64.sqrt(), -10.0 / 2.0_f64.sqrt()) } else { Vec2::new(22.0, 0.0) };
        assert!(point(&sk, "l2.start").dist(expected) < 1e-6);
    }
}

#[test]
fn pattern_edits_can_add_and_remove_seed_entities_but_not_copy_their_own_copies() {
    for circular in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]],"ids":["a"]}));
        run(&mut s, "sketch.line", json!({"points":[[10,5],[20,5]],"ids":["b"]}));
        let cmd = if circular { "sketch.pattern.circular" } else { "sketch.pattern.rectangular" };
        let params = if circular { json!({"entities":["a"],"center":"origin","count":4}) } else { json!({"entities":["a"],"count":4,"spacing":10}) };
        let original = run(&mut s, cmd, params);
        let pattern = original["pattern"].as_str().unwrap();
        let first_copies = ids(&original["curves"]);
        assert_eq!(first_copies.len(), 3);
        // Where the first copy of a seed line starting at `start` begins.
        let moved = |start: Vec2| if circular { Vec2::new(-start.y, start.x) } else { start + Vec2::new(10.0, 0.0) };
        let starts = |s: &Session, copies: &[String]| -> Vec<Vec2> { copies.iter().map(|id| point(&sketch(s), &format!("{id}.start"))).collect() };

        let before = s.doc.to_json();
        let added = run(&mut s, cmd, json!({"pattern":pattern,"entities":["a","b"]}));
        let copies = ids(&added["curves"]);
        assert_eq!(copies.len(), 6, "{cmd}: three copies of each seed");
        assert_eq!(sketch(&s).curves.len(), 8, "{cmd}: the old copies are gone, not kept beside the new ones");
        for seed in [Vec2::new(10.0, 0.0), Vec2::new(10.0, 5.0)] {
            assert!(starts(&s, &copies).iter().any(|p| p.dist(moved(seed)) < 1e-6), "{cmd}: a copy of the seed at {seed:?}");
        }
        check_relations(&s);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));

        let removed = run(&mut s, cmd, json!({"pattern":pattern,"entities":["b"]}));
        let copies = ids(&removed["curves"]);
        assert_eq!(copies.len(), 3);
        assert_eq!(sketch(&s).curves.len(), 5, "{cmd}: both seeds stay, only b is copied");
        assert!(starts(&s, &copies).iter().any(|p| p.dist(moved(Vec2::new(10.0, 5.0))) < 1e-6));
        assert!(!starts(&s, &copies).iter().any(|p| p.dist(moved(Vec2::new(10.0, 0.0))) < 1e-6), "{cmd}: a is no longer copied");
        assert!(point(&sketch(&s), "a.start").dist(Vec2::new(10.0, 0.0)) < 1e-6);
        check_relations(&s);

        let before = s.doc.to_json();
        let own_copy = copies[0].clone();
        assert!(s.execute(cmd, &json!({"pattern":pattern,"entities":["b", own_copy]})).is_err(), "{cmd}: a copy cannot seed its own pattern");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// A line drawn from a copy's end point shares that point: a changed seed list removes the copy
/// but leaves the line where it was.
#[test]
fn a_changed_seed_list_keeps_a_line_drawn_from_a_copys_end_point() {
    for circular in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]],"ids":["a"]}));
        run(&mut s, "sketch.line", json!({"points":[[10,5],[20,5]],"ids":["b"]}));
        let cmd = if circular { "sketch.pattern.circular" } else { "sketch.pattern.rectangular" };
        let params = if circular { json!({"entities":["a"],"center":"origin","count":4}) } else { json!({"entities":["a"],"count":4,"spacing":10}) };
        let original = run(&mut s, cmd, params);
        let pattern = original["pattern"].as_str().unwrap();
        let copy_end = format!("{}.end", ids(&original["curves"])[0]);
        run(&mut s, "sketch.line", json!({"points":[copy_end, [50,50]],"ids":["tail"]}));
        let sk = sketch(&s);
        assert_eq!(sk.resolve_point("tail.start"), sk.resolve_point(&copy_end), "{cmd}: the line shares the copy's point");
        let start = point(&sk, "tail.start");

        run(&mut s, cmd, json!({"pattern":pattern,"entities":["a","b"]}));
        let sk = sketch(&s);
        assert!(sk.curve_index("tail").is_some(), "{cmd}: the line stays");
        assert!(point(&sk, "tail.start").dist(start) < 1e-6, "{cmd}: the line's start stays");
        assert!(point(&sk, "tail.end").dist(Vec2::new(50.0, 50.0)) < 1e-6, "{cmd}: the line's end stays");
        assert_eq!(sk.curves.len(), 9, "{cmd}: two seeds, the line and six new copies");
        check_relations(&s);
    }
}

#[test]
fn a_changed_seed_list_survives_retiring_an_earlier_pattern_seeded_by_a_copy() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]],"ids":["a"]}));
    run(&mut s, "sketch.line", json!({"points":[[10,5],[20,5]],"ids":["b"]}));
    run(&mut s, "sketch.line", json!({"points":[[10,-50],[20,-50]],"ids":["x"]}));
    let earlier = run(&mut s, "sketch.pattern.rectangular", json!({"entities":["x"],"count":2,"spacing":10,"dir":[0,-1]}));
    let later = run(&mut s, "sketch.pattern.rectangular", json!({"entities":["a"],"count":3,"spacing":10}));
    let copy = ids(&later["curves"])[0].clone();
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":earlier["pattern"],"entities":[copy]}));

    let out = run(&mut s, "sketch.pattern.rectangular", json!({"pattern":later["pattern"],"entities":["a","b"]}));
    assert_eq!(ids(&out["curves"]).len(), 4);
    let sk = sketch(&s);
    assert_eq!(sk.patterns.len(), 1, "the earlier pattern lost its seed");
    assert_eq!(json!(sk.patterns[0].id), later["pattern"]);
    check_relations(&s);
}

#[test]
fn malformed_pattern_edits_roll_back_and_deleted_seed_does_not_panic() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]],"ids":["l1"]}));
    let out = run(&mut s, "sketch.pattern.rectangular", json!({"entities":["l1","l1"],"count":3,"spacing":10}));
    assert_eq!(ids(&out["curves"]).len(), 2);
    let before = s.doc.to_json();
    for params in [json!({"count":2.5}), json!({"count":501}), json!({"count2":500}), json!({"dir":[0,0]}), json!({"spacing":1e308})] {
        let mut params = params;
        params["pattern"] = out["pattern"].clone();
        assert!(s.execute("sketch.pattern.rectangular", &params).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
    run(&mut s, "sketch.delete", json!({"entities":["l1"]}));
    assert!(s.execute("sketch.pattern.rectangular", &json!({"pattern":out["pattern"],"count":4})).is_err());
}

#[test]
fn pattern_seed_move_and_scale_preserve_shape_and_shared_points() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0],[20,10]],"ids":["l1","l2"]}));
    let out = run(&mut s, "sketch.pattern.circular", json!({"entities":["l1","l2"],"center":"origin","count":3}));
    let sk = sketch(&s);
    assert_eq!(sk.resolve_point("l3.end"), sk.resolve_point("l4.start"));
    assert_eq!(ids(&out["created"]["constraints"]).len(), 6);
    run(&mut s, "sketch.move", json!({"entities":["l1","l2"],"translate":[5,3]}));
    assert!(point(&sketch(&s), "l1.start").dist(Vec2::new(15.0, 3.0)) < 1e-6);
    check_relations(&s);
    run(&mut s, "sketch.scale", json!({"entities":["l1","l2"],"base":"origin","factor":2}));
    assert!(point(&sketch(&s), "l1.start").dist(Vec2::new(30.0, 6.0)) < 1e-6);
    check_relations(&s);
}

#[test]
fn malformed_saved_pattern_settings_and_relations_are_refused() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]],"ids":["l1"]}));
    run(&mut s, "sketch.pattern.circular", json!({"entities":["l1"],"center":"origin","count":3}));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for key in ["count", "index", "angle", "relation", "center"] {
        let mut value = saved.clone();
        let sk = &mut value["features"][0]["sketch"];
        match key {
            "count" => sk["patterns"][0]["kind"]["count"] = json!(usize::MAX),
            "index" => sk["patterns"][0]["instances"][0]["index"] = json!([usize::MAX, 0]),
            "angle" => sk["patterns"][0]["kind"]["angle"] = json!(1e308),
            "center" => sk["patterns"][0]["kind"]["center"] = json!("missing"),
            _ => sk["constraints"][0]["offset"] = json!([1e308, 0]),
        }
        assert!(solidcraft_doc::format::read(&value.to_string()).is_err(), "{key}");
    }
    let mut legacy = saved;
    legacy["format"] = json!("solidcraft/19");
    let sk = legacy["features"][0]["sketch"].as_object_mut().unwrap();
    sk.remove("patterns");
    sk.insert("constraints".into(), json!([]));
    let read = solidcraft_doc::format::read(&legacy.to_string()).unwrap();
    assert!(read.sketch(s.active_sketch.unwrap()).unwrap().patterns.is_empty());
}

#[test]
fn patterned_arc_ellipse_spline_and_conic_follow_seed_geometry_exactly() {
    for (cmd, params) in [
        ("sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,10],"connect":false})),
        ("sketch.ellipse", json!({"center":[0,0],"major":[10,0],"minor_radius":4})),
        ("sketch.spline.fit_point", json!({"points":[[0,0],[6,8],[14,3],[20,0]],"connect":false})),
        ("sketch.conic", json!({"start":[0,0],"end":[20,0],"apex":[10,20],"rho":0.65,"connect":false})),
    ] {
        let mut s = new_sketch();
        let seed = ids(&run(&mut s, cmd, params)["curves"])[0].clone();
        let out = run(&mut s, "sketch.pattern.rectangular", json!({"entities":[seed],"count":3,"spacing":40}));
        if cmd == "sketch.spline.fit_point" {
            let sk = sketch(&s);
            let helper_count = sk.curves.iter().filter(|curve| curve.spline_handle_of.as_deref() == Some(seed.as_str())).count();
            assert_eq!(helper_count, 0, "a spline has tangent handles only when it is given them");
            for copy in ids(&out["curves"]) {
                let copy_id = &sk.curves[sk.curve_index(&copy).unwrap()].id;
                assert_eq!(sk.curves.iter().filter(|curve| curve.spline_handle_of.as_deref() == Some(copy_id.as_str())).count(), helper_count);
            }
            assert!(sk.validate_spline_handles().is_ok());
        }
        run(&mut s, "sketch.scale", json!({"entities":[seed],"base":"origin","factor":1.5}));
        let sk = sketch(&s);
        if matches!(sk.curves[sk.curve_index(&seed).unwrap()].kind, CurveKind::Conic { .. }) {
            let from = sk.exact_segs(sk.curve_index(&seed).unwrap()).unwrap()[0].point_at(0.5);
            run(&mut s, "sketch.drag", json!({"entity":seed,"from":from,"to":[from.x,from.y+2.0]}));
        }
        check_relations(&s);
        let sk = sketch(&s);
        let ci = sk.curve_index(&seed).unwrap();
        let original = sk.exact_segs(ci).unwrap_or_else(|| sk.segs(ci));
        for (i, id) in ids(&out["curves"]).iter().enumerate() {
            let ci = sk.curve_index(id).unwrap();
            let copy = sk.exact_segs(ci).unwrap_or_else(|| sk.segs(ci));
            assert_eq!(copy.len(), original.len());
            for (a, b) in original.iter().zip(copy) {
                for t in [0.0, 0.3, 0.7, 1.0] {
                    assert!(b.point_at(t).dist(a.point_at(t) + Vec2::new(40.0 * (i + 1) as f64, 0.0)) < 1e-6, "{cmd}");
                }
            }
        }
        assert!(solidcraft_doc::format::read(&s.doc.to_json()).is_ok());
    }
}

#[test]
fn circular_quantity_expression_survives_parameter_edits_undo_and_reopen() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name":"HoleAmount","expression":"5","unit":""}));
    run(&mut s, "sketch.circle.center", json!({"center":[20,0],"radius":2,"id":"seed"}));
    let out = run(&mut s, "sketch.pattern.circular", json!({"entities":["seed"],"center":"origin","count":"HoleAmount"}));
    let original = sketch(&s).patterns[0].instances.clone();
    assert_eq!(sketch(&s).curves.len(), 5);
    run(&mut s, "parameters.change", json!({"name":"HoleAmount","expression":"7"}));
    let expanded = sketch(&s);
    assert_eq!(expanded.curves.len(), 7);
    assert_eq!(expanded.patterns[0].count_expression.as_deref(), Some("HoleAmount"));
    for (before, after) in original.iter().zip(&expanded.patterns[0].instances) {
        assert_eq!(before.curves, after.curves);
        assert_eq!(before.points, after.points);
        assert_eq!(before.constraints, after.constraints);
    }
    let expected = Vec2::new(20.0 * (std::f64::consts::TAU / 7.0).det_cos(), 20.0 * (std::f64::consts::TAU / 7.0).det_sin());
    assert!(point(&expanded, &format!("{}.center", original[0].curves[0])).dist(expected) < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).curves.len(), 5);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(sketch(&s).curves.len(), 7);
    run(&mut s, "parameters.rename", json!({"name":"HoleAmount","new_name":"holes"}));
    assert_eq!(sketch(&s).patterns[0].count_expression.as_deref(), Some("holes"));
    assert!(s.execute("parameters.delete", &json!({"name":"holes"})).is_err());
    let saved = s.doc.to_json();
    // A cold evaluation must rebuild from the expression even when no engine value-edit
    // command has materialized the new copies into the document yet.
    let mut cold_doc = (*s.doc).clone();
    cold_doc.change_param("holes", "9", None, None).unwrap();
    let mut cold =
        Session { doc: solidcraft_doc::format::read(&cold_doc.to_json()).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
    cold.refresh();
    assert_eq!(sketch(&cold).curves.len(), 9);
    let mut reopened = Session { doc: solidcraft_doc::format::read(&saved).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
    reopened.refresh();
    assert_eq!(sketch(&reopened).curves.len(), 7);
    run(&mut reopened, "parameters.change", json!({"name":"holes","expression":"3"}));
    assert_eq!(sketch(&reopened).curves.len(), 3);
    run(&mut reopened, "sketch.pattern.circular", json!({"pattern":out["pattern"],"reversed":true}));
    assert_eq!(sketch(&reopened).patterns[0].count_expression.as_deref(), Some("holes"));
    run(&mut reopened, "sketch.pattern.circular", json!({"pattern":out["pattern"],"count":4}));
    assert!(sketch(&reopened).patterns[0].count_expression.is_none());
    run(&mut reopened, "parameters.change", json!({"name":"holes","expression":"6"}));
    assert_eq!(sketch(&reopened).curves.len(), 4);
}

/// #4811: an older design whose pattern count reads a parameter named `g`, now a unit, opens with
/// the count renamed with the parameter, and the pattern keeps its copies and follows it. `2 g` was
/// 2 × the parameter in the older build, so it is renamed too, though `g` after a number now reads as grams.
#[test]
fn an_older_pattern_count_on_a_parameter_named_after_a_unit_follows_its_rename() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name":"qqg","expression":"3","unit":""}));
    run(&mut s, "sketch.circle.center", json!({"center":[20,0],"radius":2,"id":"seed"}));
    run(&mut s, "sketch.pattern.circular", json!({"entities":["seed"],"center":"origin","count":"2 qqg"}));
    assert_eq!(sketch(&s).curves.len(), 6);
    // Saved by an older build, where `g` could name a parameter.
    let mut file: serde_json::Value = serde_json::from_str(&s.doc.to_json().replace("qqg", "g")).unwrap();
    file["format"] = json!("solidcraft/30");
    file.as_object_mut().unwrap().remove("format_pending");
    let doc = solidcraft_doc::format::read(&file.to_string()).unwrap();
    let mut opened = Session { doc: doc.into(), active_sketch: s.active_sketch, ..Default::default() };
    opened.refresh();
    assert_eq!(sketch(&opened).patterns[0].count_expression.as_deref(), Some("2 g_param"));
    assert_eq!(sketch(&opened).curves.len(), 6);
    run(&mut opened, "parameters.change", json!({"name":"g_param","expression":"4"}));
    assert_eq!(sketch(&opened).curves.len(), 8);
}

#[test]
fn circular_quantity_rejects_invalid_expressions_and_parameter_changes_atomically() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name":"holes","expression":"5","unit":""}));
    run(&mut s, "sketch.circle.center", json!({"center":[20,0],"radius":2,"id":"seed"}));
    for expression in ["missing", "5 mm", "1", "0", "-3", "3.5", "501", "1e309"] {
        let before = s.doc.to_json();
        assert!(s.execute("sketch.pattern.circular", &json!({"entities":["seed"],"center":"origin","count":expression})).is_err(), "{expression}");
        assert_eq!(s.doc.to_json(), before);
    }
    run(&mut s, "sketch.pattern.circular", json!({"entities":["seed"],"center":"origin","count":"holes + 1e-10"}));
    for expression in ["1", "0", "-3", "3.5", "501", "5 mm", "1e309"] {
        let before = s.doc.to_json();
        assert!(s.execute("parameters.change", &json!({"name":"holes","expression":expression})).is_err(), "{expression}");
        assert_eq!(s.doc.to_json(), before, "rejected {expression} leaves the document unchanged");
        assert_eq!(sketch(&s).curves.len(), 5);
    }
}

#[test]
fn circular_quantity_changes_keep_partial_full_centered_and_reversed_placements() {
    for angle in [90.0_f64, -90.0, 360.0, -360.0] {
        for alignment in ["right", "left", "center"] {
            for reversed in [false, true] {
                let mut s = new_sketch();
                run(&mut s, "parameters.add", json!({"name":"holes","expression":"4","unit":""}));
                run(&mut s, "sketch.circle.center", json!({"center":[20,0],"radius":2,"id":"seed"}));
                run(
                    &mut s,
                    "sketch.pattern.circular",
                    json!({"entities":["seed"],"center":"origin","count":"holes","angle":angle,"alignment":alignment,"reversed":reversed}),
                );
                for count in [6, 3] {
                    run(&mut s, "parameters.change", json!({"name":"holes","expression":count}));
                    let sk = sketch(&s);
                    let solidcraft_sketch::SketchPatternKind::Circular { alignment, .. } = sk.patterns[0].kind else { panic!("circular pattern") };
                    let step = angle / if angle.abs() == 360.0 { count as f64 } else { (count - 1) as f64 };
                    for instance in &sk.patterns[0].instances {
                        let a = (step * alignment.multiplier(instance.index[0], reversed)).to_radians();
                        let expected = Vec2::new(20.0 * a.det_cos(), 20.0 * a.det_sin());
                        assert!(point(&sk, &format!("{}.center", instance.curves[0])).dist(expected) < 1e-6);
                    }
                    sk.validate_patterns().unwrap();
                    check_relations(&s);
                }
            }
        }
    }
}

/// #5280: a pattern joins its copies into one group of unknowns, and a group larger than the
/// solver takes is refused saying so, not as an over-constraint with no constraint named.
#[test]
fn a_pattern_too_large_to_solve_says_why() {
    let hexagon = |s: &mut Session| {
        let r = run(s, "sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 2.5, "sides": 6}));
        ids(&r["curves"])
    };
    // 15 × 22 hexagons: inside the limit.
    let mut s = new_sketch();
    let lines = hexagon(&mut s);
    run(&mut s, "sketch.pattern.rectangular", json!({"entities": lines, "count": 15, "spacing": 6.5, "count2": 22, "spacing2": 6.5}));
    // 17 × 20: past it.
    let mut s = new_sketch();
    let lines = hexagon(&mut s);
    let e = s
        .execute("sketch.pattern.rectangular", &json!({"entities": lines, "count": 17, "spacing": 6.5, "count2": 20, "spacing2": 6.5}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("unknowns") && e.contains(&solidcraft_sketch::MAX_COMPONENT_VARS.to_string()) && !e.contains("conflicts with"), "{e}");
}

#[test]
fn rectangular_pattern_expressions_follow_parameters_and_survive_reopening() {
    let mut s = new_sketch();
    for (name, expression, unit) in [("pitch", "30", "mm"), ("copies", "3", "")] {
        run(&mut s, "parameters.add", json!({"name":name,"expression":expression,"unit":unit}));
    }
    run(&mut s, "sketch.circle.center", json!({"id":"seed","center":[5,5],"radius":1}));
    let out = run(
        &mut s,
        "sketch.pattern.rectangular",
        json!({"entities":["seed"],"count":"copies","spacing":"pitch","count2":"2","spacing2":"pitch / 2"}),
    );
    let first = ids(&out["curves"])[0].clone();
    assert!(!s.doc.param_users("pitch").is_empty());
    run(&mut s, "sketch.finish", json!({}));
    let mut s = Session { doc: solidcraft_doc::format::read(&s.doc.to_json()).unwrap().into(), ..Default::default() };
    s.refresh();
    run(&mut s, "parameters.change", json!({"name":"pitch","expression":"40"}));
    run(&mut s, "parameters.change", json!({"name":"copies","expression":"4"}));
    let state = s.world_state().unwrap();
    let sk = &state.sketch(1).unwrap().sketch;
    assert_eq!(sk.patterns[0].instances.len(), 7);
    assert_eq!(sk.patterns[0].instances[0].curves[0], first);
    assert!(point(sk, &format!("{first}.center")).dist(Vec2::new(5., 25.)) < 1e-6);
    let last = &sk.patterns[0].instances.last().unwrap().curves[0];
    assert!(point(sk, &format!("{last}.center")).dist(Vec2::new(125., 25.)) < 1e-6);
    run(&mut s, "parameters.change", json!({"name":"copies","expression":"2"}));
    assert_eq!(s.world_state().unwrap().sketch(1).unwrap().sketch.patterns[0].instances.len(), 3);
    run(&mut s, "parameters.change", json!({"name":"pitch","new_name":"step"}));
    let sk = s.doc.sketch(1).unwrap();
    let spacings: Vec<&str> = sk
        .constraints
        .iter()
        .filter(|c| matches!(c.kind, ConstraintKind::PatternSpacing { .. }))
        .filter_map(|c| s.doc.param(c.param.as_deref()?))
        .map(|p| p.expr.as_str())
        .collect();
    assert_eq!(spacings, ["step", "step / 2"], "each spacing dimension's parameter keeps its expression");
    assert!(s.execute("parameters.change", &json!({"delete":"step"})).is_err());
}

#[test]
fn circular_pattern_expressions_validate_inputs_and_keep_numeric_compatibility() {
    let mut s = new_sketch();
    for (name, expression, unit) in [("turn", "90", "deg"), ("copies", "3", "")] {
        run(&mut s, "parameters.add", json!({"name":name,"expression":expression,"unit":unit}));
    }
    run(&mut s, "sketch.circle.center", json!({"id":"seed","center":[20,0],"radius":1}));
    let out = run(&mut s, "sketch.pattern.circular", json!({"entities":["seed"],"center":"origin","count":"copies","angle":"turn"}));
    run(&mut s, "parameters.change", json!({"name":"turn","expression":"180"}));
    run(&mut s, "parameters.change", json!({"name":"copies","expression":"4"}));
    let sk = sketch(&s);
    let last = &sk.patterns[0].instances.last().unwrap().curves[0];
    assert!(point(&sk, &format!("{last}.center")).dist(Vec2::new(-20., 0.)) < 1e-6);
    for expression in ["2.5", "501", "0", "-1"] {
        let error = s.execute("parameters.change", &json!({"name":"copies","expression":expression})).unwrap_err().to_string();
        assert!(error.contains("whole number"), "{error}");
    }
    for (key, value, message) in [("count", json!("2.5"), "count"), ("count", json!("501"), "count"), ("angle", json!("missing + 1"), "missing")] {
        let mut p = json!({"pattern":out["pattern"]});
        p[key] = value;
        let error = s.execute("sketch.pattern.circular", &p).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
    }
    let error = s.execute("sketch.pattern.rectangular", &json!({"entities":["seed"],"count":2,"spacing":"unknown_pitch"})).unwrap_err().to_string();
    assert!(error.contains("spacing") && error.contains("unknown_pitch"), "{error}");
    run(&mut s, "sketch.pattern.circular", json!({"pattern":out["pattern"],"count":3,"angle":90}));
    assert!(serde_json::to_value(&sketch(&s).patterns[0]).unwrap().get("expressions").is_none());
    let legacy = s.doc.to_json();
    // Numeric patterns omit the optional expression field, just as older files do.
    assert!(!s.doc.to_json().contains("\"expressions\""));
    let reopened = solidcraft_doc::format::read(&legacy).unwrap();
    assert_eq!(reopened.sketch(1).unwrap().patterns[0].instances.len(), 2);
    // A design with plain numbers saves back unchanged and evaluates to the same copies.
    assert_eq!(reopened.to_json(), legacy);
    let before = sketch(&s);
    let mut s = Session { doc: reopened.into(), ..Default::default() };
    s.refresh();
    let state = s.world_state().unwrap();
    let after = &state.sketch(1).unwrap().sketch;
    for (a, b) in before.points.iter().zip(&after.points) {
        assert!(a.id == b.id && a.pos.dist(b.pos) < 1e-9, "{} moved", a.id);
    }
}

/// Where a pattern's copies stand, in slot order: the centre of each instance's first curve.
fn copy_centres(sk: &solidcraft_sketch::Sketch) -> Vec<Vec2> {
    sk.patterns[0].instances.iter().map(|instance| point(sk, &format!("{}.center", instance.curves[0]))).collect()
}

fn assert_centres(sk: &solidcraft_sketch::Sketch, expected: &[[f64; 2]]) {
    let got = copy_centres(sk);
    assert_eq!(got.len(), expected.len(), "{got:?}");
    for (at, [x, y]) in got.iter().zip(expected) {
        assert!(at.dist(Vec2::new(*x, *y)) < 1e-6, "{got:?} is not {expected:?}");
    }
}

/// #23878: a sketch Rectangular Pattern direction set by Quantity and Extent, as the solid
/// pattern's: 5 copies over 80 mm stand 20 mm apart, the extent follows a parameter, and a
/// pattern set by Quantity and Spacing saves as it always did.
#[test]
fn rectangular_count_extent_spreads_copies_over_the_extent() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name":"w","expression":"100","unit":"mm"}));
    run(&mut s, "sketch.circle.center", json!({"id":"seed","center":[0,0],"radius":1}));
    let plain = run(&mut s, "sketch.pattern.rectangular", json!({"entities":["seed"],"count":5,"spacing":10}));
    assert!(!s.doc.to_json().contains("\"row"), "a count and spacing pattern saves nothing new");
    let copies = ids(&plain["curves"]);
    // The same pattern, now by its extent: the copies keep their ids and spread over 80 mm.
    // The spacing it had is not read.
    let out = run(&mut s, "sketch.pattern.rectangular", json!({"pattern":plain["pattern"],"distance1":"count_extent","extent1":80,"spacing":3}));
    assert_eq!(ids(&out["curves"]), copies);
    assert_centres(&sketch(&s), &[[20., 0.], [40., 0.], [60., 0.], [80., 0.]]);
    check_relations(&s);
    // An edit that leaves the type out keeps it, and the extent takes an expression.
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"extent1":"w"}));
    assert_centres(&sketch(&s), &[[25., 0.], [50., 0.], [75., 0.], [100., 0.]]);
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"count":3}));
    assert_centres(&sketch(&s), &[[50., 0.], [100., 0.]]);
    assert!(!s.doc.param_users("w").is_empty());
    let before = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_centres(&sketch(&s), &[[25., 0.], [50., 0.], [75., 0.], [100., 0.]]);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "sketch.finish", json!({}));
    // Saved and read again, the extent still follows its parameter.
    let mut s = Session { doc: solidcraft_doc::format::read(&s.doc.to_json()).unwrap().into(), ..Default::default() };
    s.refresh();
    let kind = serde_json::to_value(&s.doc.sketch(1).unwrap().patterns[0].kind).unwrap();
    assert_eq!(kind["row"], json!({"distance":"count_extent","extent":"w"}));
    assert!(kind.get("row2").is_none());
    run(&mut s, "parameters.change", json!({"name":"w","expression":"120"}));
    assert_centres(&s.world_state().unwrap().sketch(1).unwrap().sketch, &[[60., 0.], [120., 0.]]);
    assert!(s.execute("parameters.change", &json!({"name":"w","expression":"-5"})).is_err(), "an extent below zero is refused");
    run(&mut s, "parameters.change", json!({"name":"w","new_name":"span"}));
    assert_eq!(serde_json::to_value(&s.doc.sketch(1).unwrap().patterns[0].kind).unwrap()["row"]["extent"], "span");
    assert!(s.execute("parameters.change", &json!({"delete":"span"})).is_err());
    // Back to Quantity and Spacing with no spacing given: the copies stay where the extent put
    // them, and the spacing is what it came to.
    run(&mut s, "sketch.edit", json!({"sketch":"Sketch1"}));
    let pattern = sketch(&s).patterns[0].id.clone();
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":pattern,"distance1":"count_spacing"}));
    assert_centres(&sketch(&s), &[[60., 0.], [120., 0.]]);
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":pattern,"count":5,"spacing":10}));
    assert_centres(&sketch(&s), &[[10., 0.], [20., 0.], [30., 0.], [40., 0.]]);
    // One instance has no gap to spread: no copies, and no refusal.
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":pattern,"distance1":"count_extent","count":1,"extent1":80}));
    assert!(sketch(&s).patterns[0].instances.is_empty());
}

/// #23878: the other distance types of a sketch Rectangular Pattern direction place the copies
/// where a solid Rectangular Pattern's do: as many spacings as fit in the extent, a last copy at
/// its end, a list of gaps used in turn, each with the alignment and Flip, and per direction.
#[test]
fn rectangular_spacing_extent_and_list_place_copies_by_their_gaps() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"id":"seed","center":[0,0],"radius":1}));
    let out = run(&mut s, "sketch.pattern.rectangular", json!({"entities":["seed"],"distance1":"spacing_extent","spacing":30,"extent1":80}));
    let edit = |s: &mut Session, extra: Value| {
        let mut params = json!({"pattern":out["pattern"]});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(s, "sketch.pattern.rectangular", params)
    };
    assert_centres(&sketch(&s), &[[30., 0.], [60., 0.]]);
    let first = ids(&out["curves"]);
    let ended = edit(&mut s, json!({"copy_at_end1":true}));
    assert_eq!(ids(&ended["curves"])[..2], first[..]);
    assert_centres(&sketch(&s), &[[30., 0.], [60., 0.], [80., 0.]]);
    check_relations(&s);
    // The spacing divides the extent: nothing to add at its end.
    edit(&mut s, json!({"extent1":"90 mm"}));
    assert_centres(&sketch(&s), &[[30., 0.], [60., 0.], [90., 0.]]);
    // A list of gaps, used in turn and from the start again. The copy at the end goes with its type.
    edit(&mut s, json!({"distance1":"count_list","count":5,"spacing_list1":[10,"20 mm",30]}));
    assert_centres(&sketch(&s), &[[10., 0.], [30., 0.], [60., 0.], [70., 0.]]);
    assert!(serde_json::to_value(&sketch(&s).patterns[0].kind).unwrap()["row"].get("copy_at_end").is_none());
    check_relations(&s);
    // Centred, the list runs out from the original the same way on both sides; flipped, the
    // other side comes first.
    edit(&mut s, json!({"alignment":"center"}));
    assert_centres(&sketch(&s), &[[10., 0.], [-10., 0.], [30., 0.], [-30., 0.]]);
    edit(&mut s, json!({"reversed":true}));
    assert_centres(&sketch(&s), &[[-10., 0.], [10., 0.], [-30., 0.], [30., 0.]]);
    edit(&mut s, json!({"distance1":"count_extent","extent1":80,"reversed":false}));
    assert_centres(&sketch(&s), &[[20., 0.], [-20., 0.], [40., 0.], [-40., 0.]]);
    edit(&mut s, json!({"alignment":"left"}));
    assert_centres(&sketch(&s), &[[-20., 0.], [-40., 0.], [-60., 0.], [-80., 0.]]);
    // Each direction has its own type; Spacing 2 left out is still the first direction's.
    edit(&mut s, json!({"distance1":"count_spacing","alignment":"right","count":2,"spacing":10,"count2":3,"distance2":"count_extent","extent2":40}));
    assert_centres(&sketch(&s), &[[0., 20.], [0., 40.], [10., 0.], [10., 20.], [10., 40.]]);
    edit(&mut s, json!({"distance1":"count_extent","extent1":15,"distance2":"count_spacing"}));
    assert_centres(&sketch(&s), &[[0., 20.], [0., 40.], [15., 0.], [15., 20.], [15., 40.]]);
    let made = run(&mut s, "sketch.circle.center", json!({"id":"other","center":[0,-50],"radius":1}));
    assert_eq!(made["curves"], json!(["other"]));
    let follows =
        run(&mut s, "sketch.pattern.rectangular", json!({"entities":["other"],"count":3,"distance1":"count_extent","extent1":30,"count2":2}));
    let sk = sketch(&s);
    let last = ids(&follows["curves"]).last().unwrap().clone();
    assert!(point(&sk, &format!("{last}.center")).dist(Vec2::new(30., -35.)) < 1e-6, "Spacing 2 left out is what direction 1 came to");
    // Along a picked line the gaps are measured along it, and the copies follow a dragged
    // original at those gaps.
    run(&mut s, "sketch.line", json!({"points":[[0,-100],[30,-60]],"ids":["guide"]}));
    run(&mut s, "sketch.circle.center", json!({"id":"third","center":[50,-50],"radius":1}));
    let along = run(
        &mut s,
        "sketch.pattern.rectangular",
        json!({"entities":["third"],"direction":"guide","dir":[0.6,0.8],"count":3,"distance1":"count_list","spacing_list1":[5,10]}),
    );
    let places = |s: &Session| -> Vec<Vec2> { ids(&along["curves"]).iter().map(|id| point(&sketch(s), &format!("{id}.center"))).collect() };
    assert!(places(&s)[0].dist(Vec2::new(53., -46.)) < 1e-6 && places(&s)[1].dist(Vec2::new(59., -38.)) < 1e-6, "{:?}", places(&s));
    run(&mut s, "sketch.drag", json!({"entity":"third.center","from":[50,-50],"to":[52,-49]}));
    check_relations(&s);
    let seed = point(&sketch(&s), "third.center");
    assert!(seed.dist(Vec2::new(50., -50.)) > 0.5, "the original moved");
    // The free guide line may turn with the drag: the gaps along it stay 5 and 10.
    assert!(
        close(places(&s)[0].dist(seed), 5.) && close(places(&s)[1].dist(seed), 15.) && close(places(&s)[0].dist(places(&s)[1]), 10.),
        "{:?}",
        places(&s)
    );
    // Saved and read again, the gaps are where they were.
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::format::read(&saved).unwrap();
    assert_eq!(reopened.to_json(), saved);
    edit(&mut s, json!({"distance1":"spacing_extent","spacing":4,"extent1":10,"copy_at_end1":true,"count2":1}));
    assert_centres(&sketch(&s), &[[4., 0.], [8., 0.], [10., 0.]]);
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(saved["features"][0]["sketch"]["patterns"][0]["kind"]["row"]["offsets"], json!([0.0, 4.0, 8.0, 10.0]));
    assert!(solidcraft_doc::format::read(&saved.to_string()).is_ok());
    for offsets in [json!([0, 4, 8]), json!([0, 4, 8, 1e308]), json!([1, 4, 8, 10])] {
        let mut broken = saved.clone();
        broken["features"][0]["sketch"]["patterns"][0]["kind"]["row"]["offsets"] = offsets.clone();
        assert!(solidcraft_doc::format::read(&broken.to_string()).is_err(), "{offsets}");
    }
}

/// #23878: hostile distance type inputs are refused with nothing changed, never a panic.
#[test]
fn malformed_rectangular_distance_types_roll_back() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"id":"seed","center":[0,0],"radius":1}));
    let before = s.doc.to_json();
    for (extra, message) in [
        (json!({"distance1":"bogus"}), "distance1"),
        (json!({"distance2":42}), "distance2"),
        (json!({"distance1":"count_extent"}), "extent1"),
        (json!({"distance1":"count_extent","extent1":-5}), "extent"),
        (json!({"distance1":"count_extent","extent1":0}), "extent"),
        (json!({"distance1":"count_extent","extent1":1e9}), "extent"),
        (json!({"distance1":"count_extent","extent1":"nope + 1"}), "nope"),
        (json!({"distance1":"count_extent","extent1":[80]}), "extent1"),
        (json!({"distance1":"count_extent","extent1":"30 deg"}), ""),
        (json!({"distance1":"count_list"}), "spacing_list1"),
        (json!({"distance1":"count_list","spacing_list1":[]}), "spacing_list1"),
        (json!({"distance1":"count_list","spacing_list1":"10"}), "spacing_list1"),
        (json!({"distance1":"count_list","spacing_list1":[10,null]}), "spacing_list1"),
        (json!({"distance1":"count_list","spacing_list1":[10,-1]}), "spacing"),
        (json!({"distance1":"count_list","spacing_list1":vec![1; 501]}), "spacing_list1"),
        (json!({"distance1":"spacing_extent","extent1":80,"spacing":-10}), "spacing"),
        (json!({"distance1":"spacing_extent","extent1":10,"spacing":30}), "longer"),
        (json!({"distance1":"spacing_extent","extent1":1e8,"spacing":0.001}), "count"),
        (json!({"distance1":"spacing_extent","extent1":400,"spacing":1,"count2":2}), "too many"),
        (json!({"distance1":"spacing_extent","extent1":80,"spacing":30,"copy_at_end1":"yes"}), "copy_at_end1"),
        (json!({"distance1":"count_extent","extent1":80,"spacing":null,"distance2":"spacing_extent","extent2":50}), "spacing2"),
        (json!({"count2":2,"distance2":"count_extent","extent2":"1e400"}), ""),
    ] {
        let mut params = json!({"entities":["seed"],"count":2,"spacing":10});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        if params["spacing"].is_null() {
            params.as_object_mut().unwrap().remove("spacing");
        }
        let error = s.execute("sketch.pattern.rectangular", &params).unwrap_err().to_string();
        assert!(error.contains(message), "{extra}: {error}");
        assert_eq!(s.doc.to_json(), before, "{extra}");
    }
}

/// #23878 (review): a row's bare number is millimetres whichever values the caller has, so an
/// inch design's extent `pitch + 1` comes to the same gap from the command, a parameter edit and
/// the feature evaluation's values; and a row's gap is among the values a parameter edit is
/// checked by.
#[test]
fn rectangular_row_lengths_read_alike_everywhere_and_row_values_are_snapshotted() {
    let mut s = new_sketch();
    run(&mut s, "document.units", json!({"units":"in"}));
    run(&mut s, "parameters.add", json!({"name":"pitch","expression":"25.4","unit":"mm"}));
    run(&mut s, "sketch.circle.center", json!({"id":"seed","center":[5,5],"radius":1}));
    let out = run(&mut s, "sketch.pattern.rectangular", json!({"entities":["seed"],"count":2,"distance1":"count_extent","extent1":"pitch + 1"}));
    let copy = ids(&out["curves"])[0].clone();
    assert!(point(&sketch(&s), &format!("{copy}.center")).dist(Vec2::new(31.4, 5.)) < 1e-6);
    let pattern = sketch(&s).patterns[0].clone();
    for vals in [s.doc.evaluation_values(), s.doc.param_values().0] {
        let mut kind = pattern.kind.clone();
        solidcraft_doc::resolve_sketch_pattern_rows(&vals, &mut kind, &pattern.expressions).unwrap();
        assert_eq!(kind, pattern.kind, "the row comes to the same gap with either map");
    }
    // What a value edit compares before and after: the row's gap is in it, so an edit that
    // only moves the row reaches the checks that refuse a sketch that stops solving.
    let before = crate::own_values(&sketch(&s));
    assert_eq!(before.get(&format!("{}.row.spacing", pattern.id)), Some(&26.4));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name":"pitch","expression":"50.8"}));
    let state = s.world_state().unwrap();
    let after = &state.sketch(1).unwrap().sketch;
    assert!(point(after, &format!("{copy}.center")).dist(Vec2::new(56.8, 5.)) < 1e-6);
    assert_ne!(crate::own_values(after), before);
}

/// #44117: in an inch design a spacing typed as `gap = 0.25 in`, with nothing for the second direction,
/// was refused: "`gap` is defined twice with different values". It defines `gap` once, as long as the
/// pattern reads it, and the pattern follows it. A bare number is in mm, as in a spacing without a name.
#[test]
fn a_pattern_length_that_defines_a_parameter_does_so_once_in_an_inch_design() {
    let seed = |units: &str| {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units":units}));
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.circle.center", json!({"id":"seed","center":[0,0],"radius":1}));
        s
    };
    let gap = |s: &Session| s.doc.eval("gap", solidcraft_doc::expr::Kind::Length).unwrap();
    let at = |s: &Session, expected: [f64; 2]| assert_centres(&s.world_state().unwrap().sketch(1).unwrap().sketch, &[expected]);
    for units in ["in", "mm"] {
        for (text, mm) in [("gap = 0.25 in", 6.35), ("gap = 5", 5.0), ("gap = 21/4", 5.25), ("gap = 5 mm", 5.0)] {
            for lengths in [
                json!({"spacing":text}),
                json!({"spacing":text,"count2":1,"spacing2":text}),
                json!({"distance1":"count_extent","extent1":text}),
                json!({"distance1":"count_list","spacing_list1":[text]}),
            ] {
                let what = format!("{lengths} in {units}");
                let mut s = seed(units);
                let undo = s.undo.len();
                let mut p = json!({"entities":["seed"],"count":2});
                p.as_object_mut().unwrap().extend(lengths.as_object().unwrap().clone());
                let out = run(&mut s, "sketch.pattern.rectangular", p);
                assert_eq!((&out["defined"], s.undo.len()), (&json!("gap"), undo + 1), "{what}: {out}");
                assert!(close(gap(&s), mm), "{what}: {}", gap(&s));
                run(&mut s, "sketch.finish", json!({}));
                let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
                at(&s, [mm, 0.0]);
                run(&mut s, "parameters.change", json!({"name":"gap","expression":"0.5 in"}));
                at(&s, [12.7, 0.0]);
            }
        }
    }
    // The second direction takes the first one's spacing, also when it gets its copies later.
    let mut s = seed("in");
    let out = run(&mut s, "sketch.pattern.rectangular", json!({"entities":["seed"],"count":2,"spacing":"gap = 0.25 in"}));
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"count":1,"count2":2,"dir2":[0,1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name":"gap","expression":"1 in"}));
    at(&s, [0.0, 25.4]);
    // On an edit. Two values for one name are still refused.
    let mut s = seed("in");
    let out = run(&mut s, "sketch.pattern.rectangular", json!({"entities":["seed"],"count":2,"spacing":"9 mm"}));
    let two = json!({"pattern":out["pattern"],"spacing":"gap = 0.25 in","count2":2,"spacing2":"gap = 0.5 in","dir2":[0,1]});
    let e = s.execute("sketch.pattern.rectangular", &two).unwrap_err().to_string();
    assert!(e.contains("defined twice with different values"), "{e}");
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern":out["pattern"],"spacing":"gap = 0.25 in"}));
    assert!(close(gap(&s), 6.35));
}

/// #44117: `gap = 0.25 in` typed again names the `gap` that is there, also one an older version saved
/// with the unit in for the same length. A text that is another length in the two units is refused.
#[test]
fn a_definition_typed_again_reuses_a_parameter_of_the_same_length_in_another_unit() {
    let again = |saved: &str, typed: &str, key: &str| {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units":"in"}));
        run(&mut s, "parameters.add", json!({"name":"w","expression":"2 mm"}));
        run(&mut s, "parameters.add", json!({"name":"n","expression":"1","unit":""}));
        run(&mut s, "parameters.add", json!({"name":"gap","expression":saved,"unit":"in"}));
        run(&mut s, "sketch.create", json!({"plane":"XY"}));
        run(&mut s, "sketch.circle.center", json!({"id":"seed","center":[0,0],"radius":1}));
        let mut p = json!({"entities":["seed"],"count":2});
        match key {
            "extent1" => (p["distance1"], p[key]) = (json!("count_extent"), json!(typed)),
            "spacing_list1" => (p["distance1"], p[key]) = (json!("count_list"), json!([typed])),
            _ => p[key] = json!(typed),
        }
        let out = s.execute("sketch.pattern.rectangular", &p).map_err(|e| e.to_string());
        (s, out)
    };
    for key in ["spacing", "extent1", "spacing_list1"] {
        for (text, mm) in [("0.25 in", 6.35), ("w + 1 mm", 3.0), ("2 * w", 4.0), ("w + (n - 1) * 1 mm", 2.0)] {
            let (mut s, out) = again(text, &format!("gap = {text}"), key);
            let out = out.unwrap_or_else(|e| panic!("{key} {text}: {e}"));
            assert!(out.get("defined").is_none(), "{key} {text}: nothing new is defined: {out}");
            let gap = s.doc.param("gap").unwrap();
            assert_eq!((gap.expr.as_str(), gap.unit.as_str()), (text, "in"), "{key}: the parameter stays as it was");
            assert_centres(&sketch(&s), &[[mm, 0.0]]);
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "parameters.change", json!({"name":"gap","expression":"0.5 in"}));
            assert_centres(&s.world_state().unwrap().sketch(1).unwrap().sketch, &[[12.7, 0.0]]);
        }
        // (`n - 1` is 0 now, so `w + (n - 1)` is 2 mm in both units, but not once `n` changes)
        for (saved, typed) in [("5", "gap = 5"), ("w + 1", "gap = w + 1"), ("w + (n - 1)", "gap = w + (n - 1)"), ("0.25 in", "gap = 0.5 in")] {
            let (s, out) = again(saved, typed, key);
            let e = out.unwrap_err();
            assert!(e.contains("already a parameter `gap`"), "{key} {saved}: {e}");
            assert!(sketch(&s).patterns.is_empty(), "{key} {saved}");
        }
    }
}

/// A fixed circle of radius 2 round (0, `y`) patterned 4 times along x, `spacing` apart, and a
/// construction line from its centre to the first copy's; the pattern's spacing dimension.
fn row_of_circles(s: &mut Session, y: f64, spacing: f64) -> String {
    let c = run(s, "sketch.circle.center", json!({"center": [0, y], "radius": 2}));
    let circle = ids(&c["curves"]).first().cloned().or_else(|| c["created"]["curves"][0].as_str().map(str::to_string)).unwrap();
    run(s, "sketch.constraint.fix", json!({"entity": circle, "fixed": true}));
    let pattern = run(s, "sketch.pattern.rectangular", json!({"entities": [circle], "count": 4, "spacing": spacing, "dir": [1, 0]}));
    let dimensions = ids(&pattern["dimensions"]);
    assert_eq!(dimensions.len(), 1, "one spacing, one dimension: {pattern}");
    run(s, "sketch.line", json!({"points": [[0, y], [spacing, y]], "construction": true}));
    dimensions[0].clone()
}

/// Checks the copies of pattern `index` stand at `xs` on `y`, each keeping the seed's radius.
fn copies_at(s: &Session, index: usize, xs: [f64; 3], y: f64) {
    let sk = sketch(s);
    let centres: Vec<Vec2> = sk.patterns[index]
        .instances
        .iter()
        .map(|i| {
            let CurveKind::Circle { c, r } = sk.curves[sk.curve_index(&i.curves[0]).unwrap()].kind else { panic!("a circle") };
            assert!(close(r, 2.0), "the copy keeps the seed's radius: {r}");
            sk.points[c].pos
        })
        .collect();
    assert_eq!(centres.len(), 3);
    for (c, x) in centres.iter().zip(xs) {
        assert!(close(c.x, x) && close(c.y, y), "{centres:?} should stand at {xs:?}");
    }
}

#[test]
fn a_patterns_spacing_turns_driven_and_other_constraints_set_it() {
    // Nothing sets it: one more freedom, the copies where they were.
    let mut s = new_sketch();
    let k = row_of_circles(&mut s, 0.0, 10.0);
    let t = run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": true}));
    assert_eq!(t["sketch"]["dof"], 1, "{t}");
    copies_at(&s, 0, [10.0, 20.0, 30.0], 0.0);

    // Equal to a level line 12 mm long, then 15 mm.
    run(&mut s, "sketch.line", json!({"points": [[0, -10], [12, -10]]}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l2"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l2.start", "fixed": true}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "type": "length", "value": 12}));
    let e = run(&mut s, "sketch.constraint.equal", json!({"a": "l1", "b": "l2"}));
    assert_eq!(e["sketch"]["dof"], 0, "{e}");
    copies_at(&s, 0, [12.0, 24.0, 36.0], 0.0);
    run(&mut s, "parameters.change", json!({"name": d["param"], "expression": "15 mm"}));
    copies_at(&s, 0, [15.0, 30.0, 45.0], 0.0);
    let measured = sketch(&s).constraints.iter().find(|c| c.id == k).and_then(|c| c.kind.value()).unwrap();
    assert!(close(measured, 15.0), "the driven dimension measures the spacing: {measured}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.active_sketch = s.active_sketch;
    copies_at(&reopened, 0, [15.0, 30.0, 45.0], 0.0);

    // Driving, the same equal is refused.
    let mut s = new_sketch();
    row_of_circles(&mut s, 0.0, 10.0);
    run(&mut s, "sketch.line", json!({"points": [[0, -10], [12, -10]]}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l2"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l2.start", "fixed": true}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "type": "length", "value": 12}));
    assert!(s.execute("sketch.constraint.equal", &json!({"a": "l1", "b": "l2"})).is_err());

    // A second row whose driven spacing follows the first row's, 7 mm, then 9 mm.
    let mut s = new_sketch();
    let first = row_of_circles(&mut s, 0.0, 7.0);
    let second = row_of_circles(&mut s, 20.0, 10.0);
    run(&mut s, "sketch.toggle_driven", json!({"constraint": second, "driven": true}));
    let e = run(&mut s, "sketch.constraint.equal", json!({"a": "l2", "b": "l1"}));
    assert_eq!(e["sketch"]["dof"], 0, "{e}");
    copies_at(&s, 1, [7.0, 14.0, 21.0], 20.0);
    let param = sketch(&s).constraints.iter().find(|c| c.id == first).and_then(|c| c.param.clone()).unwrap();
    run(&mut s, "parameters.change", json!({"name": param, "expression": "9 mm"}));
    copies_at(&s, 0, [9.0, 18.0, 27.0], 0.0);
    copies_at(&s, 1, [9.0, 18.0, 27.0], 20.0);
}

#[test]
fn a_patterns_spacing_dimension_follows_edits_and_goes_with_its_direction() {
    let mut s = new_sketch();
    let k = row_of_circles(&mut s, 0.0, 10.0);
    let pattern = sketch(&s).patterns[0].id.clone();
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "spacing": 11}));
    copies_at(&s, 0, [11.0, 22.0, 33.0], 0.0);
    let dimension = sketch(&s).constraints.iter().find(|c| c.id == k).cloned().unwrap();
    assert!(close(dimension.kind.value().unwrap(), 11.0));
    run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": true}));
    let e = s.execute("sketch.pattern.rectangular", &json!({"pattern": pattern, "spacing": 12})).unwrap_err().to_string();
    assert!(e.contains("make"), "{e}");
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "count": 5, "spacing": 11}));
    assert_eq!(sketch(&s).patterns[0].instances.len(), 4, "the spacing it has goes with a new count");
    assert!(sketch(&s).constraints.iter().any(|c| c.id == k && c.driven));
    run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "count": 4}));
    run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": false}));
    let one = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "distance1": "count_extent", "extent1": 30}));
    assert!(ids(&one["dimensions"]).is_empty(), "extent sets the spacing: {one}");
    assert!(!sketch(&s).constraints.iter().any(|c| c.id == k));
    copies_at(&s, 0, [10.0, 20.0, 30.0], 0.0);
}

#[test]
fn a_count_of_one_keeps_the_spacings_expression_and_a_driven_spacing() {
    // Edited to 1, the dimension goes and the pattern keeps its expression for a later count.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "pitch", "expression": "10", "unit": "mm"}));
    run(&mut s, "sketch.circle.center", json!({"id": "seed", "center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "seed", "fixed": true}));
    let p = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["seed"], "count": 4, "spacing": "pitch", "dir": [1, 0]}));
    let pattern = p["pattern"].as_str().unwrap().to_string();
    let one = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "count": 1}));
    assert!(ids(&one["dimensions"]).is_empty(), "{one}");
    let four = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "count": 4}));
    let [k] = <[String; 1]>::try_from(ids(&four["dimensions"])).unwrap();
    let param = sketch(&s).constraints.iter().find(|c| c.id == k).and_then(|c| c.param.clone()).unwrap();
    assert_eq!(s.doc.param(&param).map(|p| p.expr.as_str()), Some("pitch"));
    run(&mut s, "parameters.change", json!({"name": "pitch", "expression": "12"}));
    copies_at(&s, 0, [12.0, 24.0, 36.0], 0.0);

    // A count a parameter takes to 1 keeps a driven spacing, which measures again with the copies.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "copies", "expression": "4", "unit": ""}));
    run(&mut s, "sketch.circle.center", json!({"id": "seed", "center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "seed", "fixed": true}));
    let p = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["seed"], "count": "copies", "spacing": 10, "dir": [1, 0]}));
    let [k] = <[String; 1]>::try_from(ids(&p["dimensions"])).unwrap();
    let line = |s: &mut Session, points: Value, construction: bool| {
        run(s, "sketch.line", json!({"points": points, "construction": construction}))["created"]["curves"][0].as_str().unwrap().to_string()
    };
    let bridge = line(&mut s, json!([[0, 0], [10, 0]]), true);
    let width = line(&mut s, json!([[0, -10], [12, -10]]), false);
    run(&mut s, "sketch.constraint.horizontal", json!({"line": width}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{width}.start"), "fixed": true}));
    run(&mut s, "sketch.dimension", json!({"entities": [width], "type": "length", "value": 12}));
    run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": true}));
    run(&mut s, "sketch.constraint.equal", json!({"a": bridge, "b": width}));
    copies_at(&s, 0, [12.0, 24.0, 36.0], 0.0);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "copies", "expression": "1"}));
    let state = s.world_state().unwrap();
    assert!(state.sketch(1).unwrap().sketch.patterns[0].instances.is_empty());
    run(&mut s, "parameters.change", json!({"name": "copies", "expression": "4"}));
    let state = s.world_state().unwrap();
    let sk = &state.sketch(1).unwrap().sketch;
    let xs: Vec<f64> = sk.patterns[0].instances.iter().map(|i| point(sk, &format!("{}.center", i.curves[0])).x).collect();
    assert!(xs.len() == 3 && xs.iter().zip([12.0, 24.0, 36.0]).all(|(x, want)| close(*x, want)), "{xs:?}");
    let spacing = sk.constraints.iter().find(|c| c.id == k).unwrap();
    assert!(spacing.driven && close(spacing.kind.value().unwrap(), 12.0), "{spacing:?}");
}

/// Checks every copy of the first pattern stands at its slot's steps of `sx` along x and `sy`
/// along y, keeping the seed's radius.
fn grid_at(s: &Session, sx: f64, sy: f64) {
    let sk = sketch(s);
    for instance in &sk.patterns[0].instances {
        let [i, j] = instance.index;
        let CurveKind::Circle { c, r } = sk.curves[sk.curve_index(&instance.curves[0]).unwrap()].kind else { panic!("a circle") };
        let at = sk.points[c].pos;
        assert!(close(r, 2.0) && close(at.x, i as f64 * sx) && close(at.y, j as f64 * sy), "{:?} {at:?} r {r}", instance.index);
    }
}

#[test]
fn each_direction_of_a_pattern_has_its_own_spacing_dimension_driven_on_its_own() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"id": "seed", "center": [0, 0], "radius": 2}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "seed", "fixed": true}));
    let p = run(
        &mut s,
        "sketch.pattern.rectangular",
        json!({"entities": ["seed"], "count": 3, "spacing": 10, "count2": 3, "spacing2": 8, "dir": [1, 0]}),
    );
    let [along, across] = <[String; 2]>::try_from(ids(&p["dimensions"])).unwrap();
    grid_at(&s, 10.0, 8.0);
    let line = |s: &mut Session, points: Value, construction: bool| {
        run(s, "sketch.line", json!({"points": points, "construction": construction}))["created"]["curves"][0].as_str().unwrap().to_string()
    };
    let first = line(&mut s, json!([[0, 0], [10, 0]]), true);
    let second = line(&mut s, json!([[0, 0], [0, 8]]), true);
    let width = line(&mut s, json!([[0, -20], [12, -20]]), false);
    run(&mut s, "sketch.constraint.horizontal", json!({"line": width}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{width}.start"), "fixed": true}));
    let w = run(&mut s, "sketch.dimension", json!({"entities": [width], "type": "length", "value": 12}))["param"].clone();
    let height = line(&mut s, json!([[-20, 0], [-20, 6]]), false);
    run(&mut s, "sketch.constraint.vertical", json!({"line": height}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{height}.start"), "fixed": true}));
    let h = run(&mut s, "sketch.dimension", json!({"entities": [height], "type": "length", "value": 6}))["param"].clone();

    // The first direction driven, the second still drives.
    let t = run(&mut s, "sketch.toggle_driven", json!({"constraint": along, "driven": true}));
    assert_eq!(t["sketch"]["dof"], 1, "{t}");
    let e = run(&mut s, "sketch.constraint.equal", json!({"a": first, "b": width}));
    assert_eq!(e["sketch"]["dof"], 0, "{e}");
    grid_at(&s, 12.0, 8.0);
    assert!(s.execute("sketch.constraint.equal", &json!({"a": second, "b": height})).is_err(), "the second spacing still drives");

    // Then the second, each set by its own line.
    let t = run(&mut s, "sketch.toggle_driven", json!({"constraint": across, "driven": true}));
    assert_eq!(t["sketch"]["dof"], 1, "{t}");
    let e = run(&mut s, "sketch.constraint.equal", json!({"a": second, "b": height}));
    assert_eq!(e["sketch"]["dof"], 0, "{e}");
    grid_at(&s, 12.0, 6.0);
    run(&mut s, "parameters.change", json!({"name": w, "expression": "15 mm"}));
    run(&mut s, "parameters.change", json!({"name": h, "expression": "5 mm"}));
    grid_at(&s, 15.0, 5.0);
    let sk = sketch(&s);
    let value = |id: &str| sk.constraints.iter().find(|c| c.id == id).and_then(|c| c.kind.value()).unwrap();
    assert!(close(value(&along), 15.0) && close(value(&across), 5.0), "each dimension measures its own spacing");
}

/// Trimming or breaking a circle of a circular pattern opens it into an arc, which has no radius
/// of its own for the pattern to hold. It was refused with "pattern radius needs two circles or
/// ellipses" from 0.11.0 on; now the trim goes through and the pattern's association is released,
/// as trimming a patterned line's end releases it, with every circle left where it was (#27474).
#[test]
fn trimming_or_breaking_a_patterned_circle_releases_the_pattern() {
    let build = || {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":25,"id":"big"}));
        run(&mut s, "sketch.circle.center", json!({"center":[0,25],"radius":2.5,"id":"seed"}));
        let copies = ids(&run(&mut s, "sketch.pattern.circular", json!({"entities":["seed"],"center":[0,0],"count":6}))["curves"]);
        (s, copies)
    };
    // The outside of a circle centred on the big circle: the piece the trim takes, between the
    // two crossings.
    let outside = |s: &Session, id: &str| {
        let c = point(&sketch(s), &format!("{id}.center"));
        let u = c.normalized().unwrap();
        (c, c + u * 2.5)
    };
    let pattern_relations = |s: &Session| {
        sketch(s).constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::PatternPoint { .. } | ConstraintKind::PatternRadius { .. })).count()
    };
    for (command, which) in [("sketch.trim", 0), ("sketch.trim", 3), ("sketch.trim", usize::MAX), ("sketch.break", 0)] {
        let (mut s, copies) = build();
        let target = copies.get(which).cloned().unwrap_or_else(|| "seed".into());
        let centres: Vec<Vec2> =
            std::iter::once("seed").chain(copies.iter().map(String::as_str)).map(|id| point(&sketch(&s), &format!("{id}.center"))).collect();
        let (centre, at) = outside(&s, &target);
        let before = s.doc.to_json();
        let out = run(&mut s, command, json!({"curve": &target, "at": [at.x, at.y]}));
        assert_eq!(out["sketch"]["solved"], true, "{command} {target}: {out}");
        let sk = sketch(&s);
        let CurveKind::Arc { c, a, b } = sk.curves[sk.curve_index(&target).unwrap()].kind else {
            panic!("{command} {target}: {:?}", sk.curves[sk.curve_index(&target).unwrap()].kind)
        };
        assert!(sk.point(c).unwrap().dist(centre) < 1e-6, "{command} {target}");
        for p in [a, b] {
            assert!((sk.point(p).unwrap().dist(centre) - 2.5).abs() < 1e-6, "{command} {target}");
        }
        // The association goes; the circles stay where the pattern put them.
        assert!(sk.patterns.is_empty(), "{command} {target}");
        assert_eq!(pattern_relations(&s), 0, "{command} {target}");
        let after: Vec<Vec2> =
            std::iter::once("seed").chain(copies.iter().map(String::as_str)).map(|id| point(&sk, &format!("{id}.center"))).collect();
        for (was, now) in centres.iter().zip(&after) {
            assert!(was.dist(*now) < 1e-6, "{command} {target}: {was:?} -> {now:?}");
        }
        check_relations(&s);
        // It saves and reopens, and undo brings the pattern back.
        solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(sketch(&s).patterns.len(), 1);
    }
}

/// #39672: a pattern that makes fewer copies names the constraint and the dimension that were on the
/// ones it no longer makes, whether its count follows a parameter or is edited. What is on a copy
/// that stays is not named, and more copies lose nothing.
#[test]
fn fewer_copies_name_what_was_on_the_removed_ones() {
    let drawn = |count: Value| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "n", "expression": "6", "unit": ""}));
        run(&mut s, "parameters.add", json!({"name": "other", "expression": "1 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3, "id": "seed"}));
        let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["seed"], "count": count, "spacing": 10}));
        let copies = ids(&made["curves"]);
        run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, 30]], "ids": ["near"]}));
        run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 30]], "ids": ["far"]}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "near.start", "b": format!("{}.center", copies[0])}));
        run(&mut s, "sketch.constraint.coincident", json!({"a": "far.start", "b": format!("{}.center", copies[3])}));
        let ends = json!([format!("{}.center", copies[4]), "near.end"]);
        run(&mut s, "sketch.dimension", json!({"entities": ends, "type": "distance", "driven": true}));
        (s, made["pattern"].as_str().unwrap().to_string())
    };
    let kinds = |reply: &Value| -> Vec<String> {
        let lost = reply["lost_with_copies"].as_array().cloned().unwrap_or_default();
        lost.iter().map(|l| l["type"].as_str().unwrap().to_string()).collect()
    };
    let gone = ["Coincident", "LinearDimension"];

    let (mut s, _) = drawn(json!("n"));
    run(&mut s, "sketch.finish", json!({}));
    let before: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    assert_eq!(kinds(&run(&mut s, "parameters.change", json!({"name": "other", "expression": "2 mm"}))), [""; 0]);
    assert_eq!(kinds(&run(&mut s, "parameters.change", json!({"name": "n", "expression": "8"}))), [""; 0]);
    let fewer = run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    assert_eq!(kinds(&fewer), gone, "{fewer}");
    assert_eq!(fewer["lost_with_copies"][0]["sketch"], json!(before[0]), "{fewer}");
    run(&mut s, "edit.undo", json!({}));
    let many = run(&mut s, "parameters.change", json!({"changes": {"n": "3", "other": "3 mm"}}));
    assert_eq!(kinds(&many), gone, "{many}");

    let (mut s, pattern) = drawn(json!(6));
    let fewer = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "count": 3}));
    assert_eq!(kinds(&fewer), gone, "{fewer}");
    let more = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pattern, "count": 6}));
    assert_eq!(kinds(&more), [""; 0], "{more}");

    // An offset along a copy and a spline joined to it: its distance goes with the copy.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20]], "ids": ["seed"]}));
    let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["seed"], "count": 3, "spacing": 40}));
    let last = ids(&made["curves"])[1].clone();
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[80, 20], [95, 30], [110, 20]]}));
    run(&mut s, "sketch.offset", json!({"curves": [last], "distance": "2", "side": [85, 10], "chain": true}));
    assert_eq!(sketch(&s).freeform_chain_offsets.len(), 1);
    let fewer = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": made["pattern"], "count": 2}));
    assert!(sketch(&s).freeform_chain_offsets.is_empty());
    assert!(kinds(&fewer).contains(&"OffsetDimension".to_string()), "{fewer}");
}

/// A circular pattern's `count` given as a number may be 1: the original alone, no copy and no
/// relation, and the pattern can be edited to more copies and back. Given as an expression it must
/// come to 2 to 500. The command's published text says both (it said 2 to 500 for both).
#[test]
fn circular_count_of_one_keeps_the_original_alone_and_an_expression_needs_two() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[20,0],"radius":1,"id":"seed"}));
    let one = run(&mut s, "sketch.pattern.circular", json!({"entities":["seed"],"center":[0,0],"count":1}));
    assert!(ids(&one["curves"]).is_empty(), "{one}");
    assert_eq!(sketch(&s).curves.len(), 1);
    let more = run(&mut s, "sketch.pattern.circular", json!({"pattern":one["pattern"],"count":3}));
    assert_eq!(ids(&more["curves"]).len(), 2, "{more}");
    let back = run(&mut s, "sketch.pattern.circular", json!({"pattern":one["pattern"],"count":1}));
    assert!(ids(&back["curves"]).is_empty(), "{back}");
    assert_eq!(sketch(&s).curves.len(), 1);
    for (count, message) in [
        (json!(0), "from 1 to 500"),
        (json!(501), "from 1 to 500"),
        (json!("1"), "from 2 to 500"),
        (json!("1 + 0"), "from 2 to 500"),
        (json!("3.5"), "from 2 to 500"),
    ] {
        let e = s.execute("sketch.pattern.circular", &json!({"entities":["seed"],"center":[0,0],"count":count})).unwrap_err().to_string();
        assert!(e.contains(message), "{count}: {e}");
    }
}

/// #38115: patterning a closed sketch group handles count edits (reporting constraints lost on
/// removed copy axes and removing copy axes cleanly), keeps the seed at `count = 1`, recreates
/// copies without redundancy, and retires copy groups and their axes when seed entities change.
#[test]
fn patterning_a_closed_group_handles_count_edits_count_one_and_axis_cleanup() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 13]}));
    let made_group = run(&mut s, "sketch.group.make", json!({"curves": ["l1", "l2", "l3", "l4"], "scale": "fixed"}));
    let group_id = made_group["group"].as_str().unwrap().to_string();
    let seed_axis = made_group["axis"].as_str().unwrap().to_string();

    let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": [group_id], "count": 4, "spacing": 30}));
    let pat_id = made["pattern"].as_str().unwrap().to_string();
    let copy_groups = ids(&made["groups"]);
    assert_eq!(copy_groups.len(), 3, "{made}");
    assert_eq!(made["sketch"]["solved"], true, "{made}");
    let sk = sketch(&s);
    assert_eq!(sk.groups.len(), 4);
    assert_eq!(sk.curves.len(), 20);
    let copy_axes: Vec<String> = copy_groups.iter().map(|gid| sk.groups.iter().find(|g| g.id == *gid).unwrap().axis.clone()).collect();
    assert_eq!(copy_axes.len(), 3);
    sk.validate_groups().unwrap();
    sk.validate_patterns().unwrap();
    check_relations(&s);

    // Constrain the 4th (last) copy group's axis horizontal, then reduce count from 4 to 2:
    // the constraint on the retired copy axis is reported in `lost_with_copies` and both removed
    // copy groups along with their axis lines are removed without leaks.
    let last_axis = copy_axes[2].clone();
    let horiz = run(&mut s, "sketch.constraint.horizontal", json!({"line": last_axis}));
    let horiz_id = horiz["constraint"].as_str().unwrap().to_string();
    assert_eq!(horiz["sketch"]["solved"], true, "{horiz}");

    let fewer = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pat_id, "count": 2}));
    assert_eq!(fewer["sketch"]["solved"], true, "{fewer}");
    assert_eq!(ids(&fewer["groups"]), [copy_groups[0].as_str()], "{fewer}");
    let lost = fewer["lost_with_copies"].as_array().cloned().unwrap_or_default();
    assert_eq!(lost.len(), 1, "{fewer}");
    assert_eq!(lost[0]["constraint"], json!(horiz_id), "{fewer}");
    assert_eq!(lost[0]["type"], json!("Horizontal"), "{fewer}");

    let sk = sketch(&s);
    assert_eq!(sk.groups.len(), 2);
    assert!(sk.groups.iter().any(|g| g.id == group_id));
    assert!(sk.groups.iter().any(|g| g.id == copy_groups[0]));
    assert!(!sk.groups.iter().any(|g| g.id == copy_groups[1] || g.id == copy_groups[2]));
    assert!(sk.curve_index(&seed_axis).is_some());
    assert!(sk.curve_index(&copy_axes[0]).is_some());
    assert!(sk.curve_index(&copy_axes[1]).is_none(), "removed copy group axis leaked into sketch curves");
    assert!(sk.curve_index(&copy_axes[2]).is_none(), "removed copy group axis leaked into sketch curves");
    assert_eq!(sk.curves.len(), 10, "only seed and surviving copy group curves/axes should remain");
    assert!(sk.constraints.iter().all(|c| c.id != horiz_id));
    sk.validate_groups().unwrap();
    sk.validate_patterns().unwrap();
    check_relations(&s);

    // Editing to count = 1 removes the last copy group and its axis while retaining the pattern's
    // seed group reference.
    let one = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pat_id, "count": 1}));
    assert_eq!(one["sketch"]["solved"], true, "{one}");
    assert!(one.get("groups").is_none(), "count=1 should omit copy groups: {one}");
    assert!(ids(&one["groups"]).is_empty(), "{one}");
    assert!(ids(&one["curves"]).is_empty(), "{one}");
    let sk = sketch(&s);
    assert_eq!(sk.groups.len(), 1);
    assert_eq!(sk.groups[0].id, group_id);
    assert_eq!(sk.patterns.len(), 1);
    assert_eq!(sk.patterns[0].groups, [group_id.as_str()]);
    assert!(sk.patterns[0].instances.is_empty());
    assert!(sk.curve_index(&copy_axes[0]).is_none(), "count=1 must remove remaining copy axis");
    assert_eq!(sk.curves.len(), 5, "only seed group curves and axis should remain");
    sk.validate_groups().unwrap();
    sk.validate_patterns().unwrap();
    check_relations(&s);

    // Editing back to count = 3 recreates 2 copy groups cleanly with zero solver redundancy.
    let rebuilt = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pat_id, "count": 3}));
    assert_eq!(rebuilt["sketch"]["solved"], true, "{rebuilt}");
    let rebuilt_groups = ids(&rebuilt["groups"]);
    assert_eq!(rebuilt_groups.len(), 2, "{rebuilt}");
    let mut sk = sketch(&s);
    assert_eq!(sk.groups.len(), 3);
    assert_eq!(sk.curves.len(), 15);
    let rebuilt_axes: Vec<String> = rebuilt_groups.iter().map(|gid| sk.groups.iter().find(|g| g.id == *gid).unwrap().axis.clone()).collect();
    assert_eq!(rebuilt_axes.len(), 2);
    let rep = solidcraft_sketch::solve(&mut sk);
    assert_eq!(rep.status, solidcraft_sketch::SolveStatus::Solved, "{rep:?}");
    assert!(rep.redundant.is_empty(), "expected zero redundancy after count edit: {rep:?}");
    sk.validate_groups().unwrap();
    sk.validate_patterns().unwrap();
    check_relations(&s);

    // Replacing the pattern's entities with a plain circle cleanly retires both copy groups and
    // their axis lines.
    run(&mut s, "sketch.circle.center", json!({"center": [0, 40], "radius": 4, "id": "plain"}));
    let replaced = run(&mut s, "sketch.pattern.rectangular", json!({"pattern": pat_id, "entities": ["plain"]}));
    assert_eq!(replaced["sketch"]["solved"], true, "{replaced}");
    assert!(replaced.get("groups").is_none(), "plain circle pattern should produce no copy groups: {replaced}");
    assert_eq!(ids(&replaced["curves"]).len(), 2, "{replaced}");
    let mut sk = sketch(&s);
    assert_eq!(sk.groups.len(), 1);
    assert_eq!(sk.groups[0].id, group_id);
    assert_eq!(sk.patterns.len(), 1);
    assert!(sk.patterns[0].groups.is_empty());
    assert_eq!(sk.patterns[0].entities, ["plain"]);
    for gid in &rebuilt_groups {
        assert!(!sk.groups.iter().any(|g| g.id == *gid), "retired copy group {gid} still present");
    }
    for axis in &rebuilt_axes {
        assert!(sk.curve_index(axis).is_none(), "retired copy axis {axis} leaked into sketch curves");
    }
    assert!(sk.curve_index(&seed_axis).is_some(), "seed group axis must stay");
    assert_eq!(sk.curves.len(), 8, "expected seed group (5) + plain circle + 2 copy circles");
    let rep = solidcraft_sketch::solve(&mut sk);
    assert_eq!(rep.status, solidcraft_sketch::SolveStatus::Solved, "{rep:?}");
    assert!(rep.redundant.is_empty(), "expected zero redundancy after entity replacement: {rep:?}");
    sk.validate_groups().unwrap();
    sk.validate_patterns().unwrap();
    check_relations(&s);
}

/// #38115: patterning a closed sketch group together with plain curves, retiring the pattern by
/// ungrouping a copy group while leaving remaining groups independent, and enforcing open-group
/// and carried-pattern refusals.
#[test]
fn patterning_a_closed_group_supports_mixed_entities_retirement_and_refusals() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [15, -5], "p1": [25, 5]}));
    let made_group = run(&mut s, "sketch.group.make", json!({"curves": ["l1", "l2", "l3", "l4"], "scale": "fixed"}));
    let group_id = made_group["group"].as_str().unwrap().to_string();
    run(&mut s, "sketch.circle.center", json!({"center": [35, 0], "radius": 3, "id": "plain"}));

    let out = run(&mut s, "sketch.pattern.circular", json!({"entities": [group_id, "plain"], "center": [0, 0], "count": 3}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    let copy_groups = ids(&out["groups"]);
    assert_eq!(copy_groups.len(), 2, "{out}");
    let copy_curves = ids(&out["curves"]);
    let mut sk = sketch(&s);
    let copy_circles: Vec<String> =
        copy_curves.iter().filter(|id| matches!(sk.curves[sk.curve_index(id.as_str()).unwrap()].kind, CurveKind::Circle { .. })).cloned().collect();
    assert_eq!(copy_circles.len(), 2, "expected 2 copy circles in {out}");
    for (cid, expected) in copy_circles.iter().zip([Vec2::new(-17.5, 30.31088913245535), Vec2::new(-17.5, -30.31088913245535)]) {
        let pos = point(&sk, &format!("{cid}.center"));
        assert!((pos.x - expected.x).abs() < 1e-6 && (pos.y - expected.y).abs() < 1e-6, "{cid}: {pos:?} vs {expected:?}");
    }
    assert_eq!(sk.groups.len(), 3);
    assert_eq!(sk.patterns.len(), 1);
    assert_eq!(sk.patterns[0].groups, [group_id.as_str()]);
    assert!(sk.patterns[0].entities.iter().any(|e| e == "plain"));
    let rep = solidcraft_sketch::solve(&mut sk);
    assert_eq!(rep.status, solidcraft_sketch::SolveStatus::Solved, "{rep:?}");
    assert!(rep.redundant.is_empty(), "expected zero redundancy on mixed circular pattern: {rep:?}");
    sk.validate_groups().unwrap();
    sk.validate_patterns().unwrap();
    check_relations(&s);

    // Ungrouping one copy group releases the pattern association while leaving the remaining
    // groups valid and independent.
    let ungrouped = run(&mut s, "sketch.group.ungroup", json!({"group": copy_groups[0]}));
    assert_eq!(ungrouped["sketch"]["solved"], true, "{ungrouped}");
    let mut sk = sketch(&s);
    assert!(sk.patterns.is_empty(), "ungrouping a copy group must release the pattern");
    assert!(sk.constraints.iter().all(|c| !matches!(c.kind, ConstraintKind::PatternPoint { .. } | ConstraintKind::PatternRadius { .. })));
    assert_eq!(sk.groups.len(), 2);
    assert!(sk.groups.iter().any(|g| g.id == group_id));
    assert!(sk.groups.iter().any(|g| g.id == copy_groups[1]));
    assert!(!sk.groups.iter().any(|g| g.id == copy_groups[0]));
    assert!(sk.pattern_copy_group(&copy_groups[1]).is_none());
    let rep = solidcraft_sketch::solve(&mut sk);
    assert_eq!(rep.status, solidcraft_sketch::SolveStatus::Solved, "{rep:?}");
    assert!(rep.redundant.is_empty(), "expected zero redundancy after ungrouping copy group: {rep:?}");
    sk.validate_groups().unwrap();
    sk.validate_patterns().unwrap();
    check_relations(&s);

    // While a group is open, patterning that open group by ID or patterning an outside curve
    // are both refused without mutating the design.
    run(&mut s, "sketch.group.open", json!({"group": group_id}));
    let before = s.doc.to_json();
    let err = s.execute("sketch.pattern.rectangular", &json!({"entities": [group_id], "count": 2, "spacing": 20})).unwrap_err().to_string();
    assert!(err.contains("open"), "expected open-group refusal: {err}");
    assert_eq!(s.doc.to_json(), before);

    let err = s.execute("sketch.pattern.rectangular", &json!({"entities": ["plain"], "count": 2, "spacing": 20})).unwrap_err().to_string();
    assert!(err.contains("outside group"), "expected outside-curve refusal while group is open: {err}");
    assert_eq!(s.doc.to_json(), before);

    // Editing a pattern carried inside a closed group via `sketch.pattern.rectangular` is refused.
    let mut carried_session = new_sketch();
    run(&mut carried_session, "sketch.circle.center", json!({"center": [5, 5], "radius": 2, "id": "hole"}));
    let inner = run(&mut carried_session, "sketch.pattern.rectangular", json!({"entities": ["hole"], "count": 3, "spacing": 10}));
    let inner_pat = inner["pattern"].as_str().unwrap().to_string();
    let carried = run(&mut carried_session, "sketch.group.make", json!({"curves": ["hole"]}));
    let carried_id = carried["group"].as_str().unwrap().to_string();
    let sk = sketch(&carried_session);
    assert!(sk.is_closed_group_pattern(&inner_pat));
    assert_eq!(sk.group_carrying_pattern(&inner_pat).map(|g| g.id.as_str()), Some(carried_id.as_str()));
    sk.validate_groups().unwrap();
    sk.validate_patterns().unwrap();
    let before_carried = carried_session.doc.to_json();
    let err = carried_session.execute("sketch.pattern.rectangular", &json!({"pattern": inner_pat, "count": 4})).unwrap_err().to_string();
    assert!(err.contains("Edit Group Contents"), "expected carried-pattern edit refusal: {err}");
    assert_eq!(carried_session.doc.to_json(), before_carried);

    // Multi-group pattern created in reverse group order `[B, A]`: a count-only edit must keep
    // surviving copy group IDs and constraints on their axes intact.
    let mut multi = new_sketch();
    run(&mut multi, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    run(&mut multi, "sketch.circle.center", json!({"center": [0, 0], "radius": 3, "id": "ca"}));
    run(&mut multi, "sketch.circle.center", json!({"center": [0, 20], "radius": 3, "id": "cb"}));
    let ga = run(&mut multi, "sketch.group.make", json!({"curves": ["ca"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    let gb = run(&mut multi, "sketch.group.make", json!({"curves": ["cb"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    let mp = run(&mut multi, "sketch.pattern.rectangular", json!({"entities": [&gb, &ga], "count": "n", "spacing": 25}));
    let mp_id = mp["pattern"].as_str().unwrap().to_string();
    let copy_ids_before: Vec<String> = ids(&mp["groups"]);
    assert_eq!(copy_ids_before.len(), 4);
    let first_copy_axis = sketch(&multi).groups.iter().find(|b| b.id == copy_ids_before[0]).unwrap().axis.clone();
    let pin_id = run(&mut multi, "sketch.constraint.horizontal", json!({"line": &first_copy_axis}))["constraint"].as_str().unwrap().to_string();
    // Changing parameter `n` from 3 -> 5 on a patterned closed group creates 4 copy instances (8 copy groups).
    run(&mut multi, "parameters.change", json!({"name": "n", "expression": "5"}));
    assert_eq!(sketch(&multi).patterns[0].instances.len(), 4, "parameter-driven count 3 -> 5 must create 4 instances");
    // Count-only edit back to 4 preserves surviving copy group IDs and their axis constraint.
    let edited = run(&mut multi, "sketch.pattern.rectangular", json!({"pattern": &mp_id, "count": 4}));
    let copy_ids_after: Vec<String> = ids(&edited["groups"]);
    for old_id in &copy_ids_before {
        assert!(copy_ids_after.contains(old_id), "surviving copy group {old_id} must keep its ID: {copy_ids_after:?}");
    }
    assert!(sketch(&multi).constraints.iter().any(|c| c.id == pin_id), "axis constraint on surviving copy group must remain");
    check_relations(&multi);

    // Mixed pattern `[l1, l2, l3]` where the group owns `[l1, l3]` and `l2` is plain: renaming the
    // group keeps canonical entity order so a later count-only edit preserves surviving copy IDs.
    let mut mixed = new_sketch();
    run(&mut mixed, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["l1"]}));
    run(&mut mixed, "sketch.line", json!({"points": [[0, 10], [10, 10]], "ids": ["l2"]}));
    run(&mut mixed, "sketch.line", json!({"points": [[0, 20], [10, 20]], "ids": ["l3"]}));
    let mg = run(&mut mixed, "sketch.group.make", json!({"curves": ["l1", "l3"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    let mpat = run(&mut mixed, "sketch.pattern.rectangular", json!({"entities": [&mg, "l2"], "count": 2, "spacing": 25}));
    let mpat_id = mpat["pattern"].as_str().unwrap().to_string();
    let mcopy_before = ids(&mpat["groups"]);
    assert_eq!(sketch(&mixed).patterns[0].entities, ["l1", "l2", "l3"]);
    run(&mut mixed, "sketch.group.properties", json!({"group": &mg, "name": "Renamed"}));
    assert_eq!(sketch(&mixed).patterns[0].entities, ["l1", "l2", "l3"]);
    let mpat_after = run(&mut mixed, "sketch.pattern.rectangular", json!({"pattern": &mpat_id, "count": 3}));
    let mcopy_after = ids(&mpat_after["groups"]);
    assert!(mcopy_after.contains(&mcopy_before[0]), "count-only edit after rename must keep surviving copy group: {mcopy_after:?}");
    check_relations(&mixed);

    // Shared-endpoint mixed pattern: group owns `[s1, s2]` and plain sibling `s3` shares `s2`'s
    // end point. Removing `s2` from the seed group retains the shared endpoint mapping and adds a
    // `PatternPoint` relation so the copied plain sibling stays constrained to the seed.
    let mut shared = new_sketch();
    run(&mut shared, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["s1"]}));
    run(&mut shared, "sketch.line", json!({"points": [[10, 0], [10, 10]], "ids": ["s2"]}));
    run(&mut shared, "sketch.line", json!({"points": [[10, 10], [20, 10]], "ids": ["s3"]}));
    let sg = run(&mut shared, "sketch.group.make", json!({"curves": ["s1", "s2"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    let spat = run(&mut shared, "sketch.pattern.rectangular", json!({"entities": [&sg, "s3"], "count": 2, "spacing": 30}));
    let copy_s3_id = ids(&spat["curves"]).last().unwrap().clone();
    run(&mut shared, "sketch.group.properties", json!({"group": &sg, "remove": ["s2"]}));
    check_relations(&shared);
    let shared_sk = sketch(&shared);
    let seed_s3_a = shared_sk.curves[shared_sk.curve_index("s3").unwrap()].kind.ends().unwrap().0;
    let copy_s3_a = shared_sk.curves[shared_sk.curve_index(&copy_s3_id).unwrap()].kind.ends().unwrap().0;
    let seed_s3_a_id = shared_sk.points[seed_s3_a].id.clone();
    let copy_s3_a_id = shared_sk.points[copy_s3_a].id.clone();
    assert!(
        shared_sk.patterns[0].instances[0].points.iter().any(|(s, q)| *s == seed_s3_a_id && *q == copy_s3_a_id),
        "shared endpoint mapping must survive when `s2` leaves the group"
    );
    assert!(
        shared_sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PatternPoint { p, q, .. } if p == seed_s3_a && q == copy_s3_a)),
        "shared endpoint must gain a PatternPoint relation after leaving the copy group"
    );
    run(&mut shared, "sketch.drag", json!({"entity": "s3.start", "from": [10, 10], "to": [12, 14]}));
    check_relations(&shared);
    let moved_sk = sketch(&shared);
    let seed_pos = moved_sk.points[moved_sk.point_index(&seed_s3_a_id).unwrap()].pos;
    let copy_pos = moved_sk.points[moved_sk.point_index(&copy_s3_a_id).unwrap()].pos;
    assert!(
        (copy_pos.x - (seed_pos.x + 30.0)).abs() < 1e-5 && (copy_pos.y - seed_pos.y).abs() < 1e-5,
        "plain sibling copy must keep following seed: seed={seed_pos:?} copy={copy_pos:?}"
    );

    // Explicit standalone point patterned alongside a group: adding a curve through that point to
    // the group absorbs the copied point, and removing that curve restores the point mapping and
    // its `PatternPoint` relation instead of deleting the copied point.
    let mut pt_pat = new_sketch();
    run(&mut pt_pat, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["g1"]}));
    let pt_res = run(&mut pt_pat, "sketch.point", json!({"point": [15, 10], "id": "solo"}));
    let standalone_pt = pt_res["point"].as_str().unwrap().to_string();
    let pg = run(&mut pt_pat, "sketch.group.make", json!({"curves": ["g1"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    run(&mut pt_pat, "sketch.pattern.rectangular", json!({"entities": [&pg, &standalone_pt], "count": 2, "spacing": 30}));
    let copy_pt_id = sketch(&pt_pat).patterns[0].instances[0]
        .points
        .iter()
        .find(|(s, _)| s == &standalone_pt)
        .map(|(_, q)| q.clone())
        .expect("standalone point must have a copy");
    run(&mut pt_pat, "sketch.line", json!({"points": [[10, 0], [15, 10]], "ids": ["bridge"]}));
    run(&mut pt_pat, "sketch.group.properties", json!({"group": &pg, "add": ["bridge"]}));
    run(&mut pt_pat, "sketch.group.properties", json!({"group": &pg, "remove": ["bridge"]}));
    check_relations(&pt_pat);
    let after_pt = sketch(&pt_pat);
    let sp_idx = after_pt.point_index(&standalone_pt).expect("seed point survives");
    let qp_idx = after_pt.point_index(&copy_pt_id).expect("explicit standalone copy point must survive");
    assert!(
        after_pt.patterns[0].instances[0].points.iter().any(|(s, q)| s == &standalone_pt && q == &copy_pt_id),
        "explicit standalone point mapping must be retained"
    );
    assert!(
        after_pt.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PatternPoint { p, q, .. } if p == sp_idx && q == qp_idx)),
        "explicit standalone point must regain its PatternPoint relation"
    );

    // Finish Sketch while an open patterned seed group is edited closes the seed group and syncs
    // the edit to its copies cleanly.
    run(&mut pt_pat, "sketch.group.open", json!({"group": &pg}));
    run(&mut pt_pat, "sketch.circle.center", json!({"center": [5, 5], "radius": 2, "id": "pin_on_finish"}));
    run(&mut pt_pat, "sketch.finish", json!({}));
    let finished_sk = pt_pat.doc.sketch(1).unwrap();
    assert!(finished_sk.open_group_now().is_none(), "Finish Sketch must close the open patterned seed group");
    assert_eq!(finished_sk.groups.len(), 2);
    assert_eq!(finished_sk.groups[0].curves.len(), 2);
    assert_eq!(finished_sk.groups[1].curves.len(), 2, "Finish Sketch must propagate new seed curves to copy groups");

    // Older-build recovery: if an older build ungrouped a copy group while preserving the opaque
    // `patterns[*].groups` / `instances[*].groups` fields on save, reopening retires the stale
    // pattern with a load warning while keeping surviving groups and geometry valid.
    let mut downgraded: Value = serde_json::from_str(&pt_pat.doc.to_json()).unwrap();
    downgraded["features"][0]["sketch"]["groups"].as_array_mut().unwrap().remove(1);
    let reopened = solidcraft_doc::format::read(&downgraded.to_string()).expect("older-build ungrouped copy must recover cleanly");
    assert!(
        reopened.load_warnings.iter().any(|w| w.contains("retired sketch pattern")),
        "expected load warning for retired stale pattern: {:?}",
        reopened.load_warnings
    );
    let mut rec_sk = reopened.sketch(1).unwrap().clone();
    assert!(rec_sk.patterns.is_empty(), "stale pattern association must be retired");
    assert_eq!(rec_sk.groups.len(), 1, "surviving seed group must stay intact");
    rec_sk.validate_groups().unwrap();
    rec_sk.validate_patterns().unwrap();
    let rep = solidcraft_sketch::solve(&mut rec_sk);
    assert_eq!(rep.status, solidcraft_sketch::SolveStatus::Solved, "{rep:?}");
    assert!(rep.redundant.is_empty(), "recovered sketch must solve with zero redundancy: {rep:?}");

    // Tampered stale pattern naming an unrelated constraint in `instances[0].constraints` must
    // be rejected instead of deleting the unrelated constraint during load repair.
    let mut tampered_stale = downgraded.clone();
    let unrelated_cid = tampered_stale["features"][0]["sketch"]["constraints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| !matches!(c["type"].as_str(), Some("pattern_point" | "pattern_radius")))
        .map(|c| c["id"].as_str().unwrap().to_string())
        .expect("expected an unrelated constraint in sketch");
    tampered_stale["features"][0]["sketch"]["patterns"][0]["instances"][0]["constraints"].as_array_mut().unwrap().push(json!(unrelated_cid));
    assert!(
        solidcraft_doc::format::read(&tampered_stale.to_string()).is_err(),
        "stale pattern naming an unrelated or missing instance constraint must be rejected"
    );

    let mut unnamed = downgraded.clone();
    unnamed["features"][0]["sketch"]["patterns"][0]["id"] = json!("");
    assert!(solidcraft_doc::format::read(&unnamed.to_string()).is_err());

    // Incomplete stale pattern (`count = 2, count2 = 1`, empty `instances`, missing group) must
    // be left untouched by repair so `validate_patterns` rejects it as incomplete.
    let mut incomplete_stale = downgraded;
    incomplete_stale["features"][0]["sketch"]["patterns"][0]["instances"] = json!([]);
    assert!(
        solidcraft_doc::format::read(&incomplete_stale.to_string()).is_err(),
        "incomplete stale pattern must be rejected rather than silently retired"
    );

    // Older-build recovery: if an older build opened a group carrying a pattern and saved before
    // closing it (restoring the opaque `patterns` field on the open group), reopening clears the
    // stale carried records with a load warning and re-closes the group cleanly; malformed carried
    // metadata on an open group is still rejected.
    let mut carry_s = new_sketch();
    run(&mut carry_s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["cl1"]}));
    run(&mut carry_s, "sketch.pattern.rectangular", json!({"entities": ["cl1"], "count": 2, "spacing": 20}));
    run(&mut carry_s, "sketch.group.make", json!({"curves": ["cl1"], "scale": "fixed"}));
    let mut open_carry: Value = serde_json::from_str(&carry_s.doc.to_json()).unwrap();
    open_carry["features"][0]["sketch"]["groups"][0]["open"] = json!({"driving": [], "outside": [], "points": [], "own": []});
    let reopened_open = solidcraft_doc::format::read(&open_carry.to_string()).expect("older-build open carrying group must recover cleanly");
    assert!(
        reopened_open.load_warnings.iter().any(|w| w.contains("cleared stale carried patterns from open group")),
        "expected load warning for open group with carried patterns: {:?}",
        reopened_open.load_warnings
    );
    let rec_open_sk = reopened_open.sketch(1).unwrap();
    assert!(!rec_open_sk.groups[0].is_open(), "reopened group closes on load");
    assert_eq!(rec_open_sk.groups[0].patterns.len(), 1, "intact carried pattern is recaptured on close");
    rec_open_sk.validate_groups().unwrap();
    rec_open_sk.validate_patterns().unwrap();
    let mut hostile_open = open_carry;
    hostile_open["features"][0]["sketch"]["groups"][0]["patterns"][0]["offsets"] = json!([5.0]);
    assert!(solidcraft_doc::format::read(&hostile_open.to_string()).is_err(), "malformed carried pattern on open group must still be rejected");

    // Parameter-driven PatternSpacing updates are consistently deferred while a pattern's seed
    // group is open (matching expression-driven pattern inputs) and apply once the seed closes.
    let mut open_sp = new_sketch();
    run(&mut open_sp, "parameters.add", json!({"name": "gap", "expression": "30 mm"}));
    run(&mut open_sp, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["sp1"]}));
    let sp_gid = run(&mut open_sp, "sketch.group.make", json!({"curves": ["sp1"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    let sp_pat = run(&mut open_sp, "sketch.pattern.rectangular", json!({"entities": [&sp_gid], "count": 2, "spacing": "gap"}));
    let sp_copy = ids(&sp_pat["groups"])[0].clone();
    run(&mut open_sp, "sketch.group.open", json!({"group": &sp_gid}));
    run(&mut open_sp, "parameters.change", json!({"name": "gap", "expression": "45 mm"}));
    assert!(sketch(&open_sp).open_group_now().is_some(), "seed group remains open while spacing change is deferred");
    run(&mut open_sp, "sketch.group.close", json!({}));
    {
        let sk = sketch(&open_sp);
        let so = sk.point(sk.resolve_point(&format!("{}.start", sk.groups.iter().find(|b| b.id == sp_gid).unwrap().axis)).unwrap()).unwrap();
        let co = sk.point(sk.resolve_point(&format!("{}.start", sk.groups.iter().find(|b| b.id == sp_copy).unwrap().axis)).unwrap()).unwrap();
        assert!((co.x - so.x - 45.0).abs() < 1e-4, "deferred spacing applies on close: seed={so:?} copy={co:?}");
    }

    // Reducing pattern B's count when earlier pattern A (lower index in `sk.patterns`) uses a
    // retired copy group of B prunes A and shifts B's index down: the command must resolve B by id.
    let mut chain = new_sketch();
    run(&mut chain, "sketch.line", json!({"points": [[0, 50], [10, 50]], "ids": ["tmp"]}));
    let pat_a = run(&mut chain, "sketch.pattern.rectangular", json!({"entities": ["tmp"], "count": 2, "spacing": 20}))["pattern"]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut chain, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["seed_b"]}));
    let gb = run(&mut chain, "sketch.group.make", json!({"curves": ["seed_b"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    let pat_b_res = run(&mut chain, "sketch.pattern.rectangular", json!({"entities": [&gb], "count": 3, "spacing": 30}));
    let pat_b = pat_b_res["pattern"].as_str().unwrap().to_string();
    let copy_b2 = ids(&pat_b_res["groups"])[1].clone();
    // Re-seed earlier pattern A (index 0) onto B's second copy group (B is at index 1).
    run(&mut chain, "sketch.pattern.rectangular", json!({"pattern": &pat_a, "entities": [&copy_b2], "count": 2, "spacing": 20, "dir": [0, 1]}));
    assert_eq!(sketch(&chain).patterns[0].id, pat_a);
    assert_eq!(sketch(&chain).patterns[1].id, pat_b);
    let shrunk = run(&mut chain, "sketch.pattern.rectangular", json!({"pattern": &pat_b, "count": 2}));
    assert_eq!(shrunk["pattern"].as_str(), Some(pat_b.as_str()));
    assert_eq!(sketch(&chain).patterns.len(), 1, "earlier dependent pattern A pruned cleanly");
    assert_eq!(sketch(&chain).patterns[0].id, pat_b);
    check_relations(&chain);

    // `sketch.finish_auto_constrain` on an open patterned seed whose edit cannot propagate to
    // copies must fail atomically and leave the sketch & seed group open for retry rather than
    // dropping the seed group and stranding old copies.
    let mut auto_fail = new_sketch();
    run(&mut auto_fail, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["af1"]}));
    let af_g = run(&mut auto_fail, "sketch.group.make", json!({"curves": ["af1"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    run(&mut auto_fail, "sketch.pattern.rectangular", json!({"entities": [&af_g], "count": 2, "spacing": 950_000_000.0}));
    run(&mut auto_fail, "sketch.group.open", json!({"group": &af_g}));
    run(&mut auto_fail, "sketch.line", json!({"points": [[100_000_000.0, 0], [100_000_010.0, 0]], "ids": ["af_far"]}));
    let before_auto_fail = serde_json::to_value(&*auto_fail.doc).unwrap();
    for result in [solidcraft_io::write_design(&auto_fail.doc), solidcraft_io::write_design_container(&auto_fail.doc)] {
        assert!(result.unwrap_err().to_string().contains("cannot close group"));
    }
    assert!(solidcraft_io::write_design_container_as_is(&auto_fail.doc).is_ok());
    assert_eq!(serde_json::to_value(&*auto_fail.doc).unwrap(), before_auto_fail);
    let err_msg = auto_fail.execute("sketch.finish_auto_constrain", &json!({})).unwrap_err().to_string();
    assert!(err_msg.contains("cannot close group"), "expected checked close failure: {err_msg}");
    assert_eq!(
        serde_json::to_value(&*auto_fail.doc).unwrap(),
        before_auto_fail,
        "failed Finish with AutoConstrain must roll back any added auto-constraints and parameters"
    );
    assert!(auto_fail.active_sketch.is_some(), "sketch stays open for retry after failed Finish with AutoConstrain");
    let af_sk = sketch(&auto_fail);
    assert!(af_sk.open_group_now().is_some(), "open patterned seed group stays intact for retry");
    assert_eq!(af_sk.groups.len(), 2, "seed and copy group both survive failed Finish with AutoConstrain");
    assert_eq!(af_sk.patterns.len(), 1, "pattern relationship stays intact for retry");
    run(&mut auto_fail, "sketch.delete", json!({"entities": ["af_far"]}));
    run(&mut auto_fail, "sketch.finish_auto_constrain", json!({}));
    assert!(auto_fail.active_sketch.is_none(), "retry succeeds after removing out-of-range curve");
    let done_sk = auto_fail.doc.sketch(1).unwrap();
    assert!(done_sk.open_group_now().is_none());
    assert_eq!(done_sk.groups.len(), 2);
    assert_eq!(done_sk.patterns.len(), 1);

    // Undo an unpropagatable edit inside an open patterned seed and then Finish Sketch: Finish
    // must drop the unclosable redo step rather than rewriting it into a detached pattern copy.
    let mut redo_guard = new_sketch();
    run(&mut redo_guard, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["rg1"]}));
    let rg = run(&mut redo_guard, "sketch.group.make", json!({"curves": ["rg1"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    run(&mut redo_guard, "sketch.pattern.rectangular", json!({"entities": [&rg], "count": 2, "spacing": 950_000_000.0}));
    run(&mut redo_guard, "sketch.group.open", json!({"group": &rg}));
    run(&mut redo_guard, "sketch.line", json!({"points": [[100_000_000.0, 0], [100_000_010.0, 0]], "ids": ["rg_far"]}));
    run(&mut redo_guard, "edit.undo", json!({}));
    run(&mut redo_guard, "sketch.finish", json!({}));
    assert!(
        redo_guard.execute("edit.redo", &json!({})).is_err() || {
            let sk = redo_guard.doc.sketch(1).unwrap();
            sk.groups.len() == 2 && sk.patterns.len() == 1
        },
        "Redo after Finish must never land on a detached patterned seed group"
    );
}

// Removing an endpoint removes the original curve while leaving Edit Group Contents open.
// Deleting the entire group by its curve id would close it first and remove the new curves too.
fn remove_original_line(s: &mut Session) {
    let sk = s.doc.sketch(1).unwrap();
    let end = sk.points[sk.resolve_point("original.end").unwrap()].id.clone();
    run(s, "sketch.delete", json!({"entities": [end]}));
    let sk = s.doc.sketch(1).unwrap();
    assert!(sk.open_group_now().unwrap().curves.is_empty());
    assert_eq!(sk.patterns.len(), 1);
}

#[test]
fn saving_a_replaced_pattern_seed_closes_only_the_saved_copy() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["original"]}));
    let group = run(&mut s, "sketch.group.make", json!({"curves": ["original"]}))["group"].clone();
    let pattern = run(&mut s, "sketch.pattern.rectangular", json!({"entities": [group], "count": 2, "spacing": 30}));
    run(&mut s, "sketch.group.open", json!({"group": group}));
    run(&mut s, "sketch.circle.center", json!({"center": [5, 5], "radius": 2, "id": "replacement"}));
    remove_original_line(&mut s);
    let before = serde_json::to_value(&*s.doc).unwrap();
    for bytes in [
        solidcraft_io::write_design(&s.doc).unwrap(),
        solidcraft_io::write_design_container(&s.doc).unwrap(),
        solidcraft_io::write_recovery_container(&s.doc, None).unwrap(),
    ] {
        let reopened = solidcraft_io::read_design(&bytes).unwrap();
        let sk = reopened.sketch(1).unwrap();
        assert!(sk.open_group_now().is_none());
        assert_eq!(sk.patterns.len(), 1);
        assert_eq!(sk.patterns[0].id, pattern["pattern"]);
        assert_eq!(sk.groups.len(), 2);
        assert_eq!(sk.groups[0].curves, ["replacement"]);
        assert_eq!(sk.groups[1].id, pattern["groups"][0]);
        let center = point(sk, &format!("{}.center", sk.groups[1].curves[0]));
        assert!((center.x - 35.0).abs() < 1e-6 && (center.y - 5.0).abs() < 1e-6, "{center:?}");
    }
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
}

#[test]
fn stale_group_repair_rejects_two_patterns_claiming_the_same_copy() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["seed"]}));
    let group = run(&mut s, "sketch.group.make", json!({"curves": ["seed"]}))["group"].clone();
    for dir in [[1, 0], [0, 1]] {
        run(&mut s, "sketch.pattern.rectangular", json!({"entities": [group], "count": 2, "spacing": 30, "dir": dir}));
    }
    let mut file = serde_json::to_value(&*s.doc).unwrap();
    let sk = &mut file["features"][0]["sketch"];
    let missing = sk["groups"][1]["id"].clone();
    sk["groups"].as_array_mut().unwrap().remove(1);
    assert!(solidcraft_doc::format::read(&file.to_string()).is_ok());
    file["features"][0]["sketch"]["patterns"][1]["instances"][0]["groups"][0][1] = missing;
    assert!(solidcraft_doc::format::read(&file.to_string()).is_err(), "both patterns claimed the missing copy");
}

#[test]
fn undo_after_another_tool_finishes_a_patterned_seed_keeps_the_copies() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["original"]}));
    let group = run(&mut s, "sketch.group.make", json!({"curves": ["original"], "scale": "fixed"}))["group"].as_str().unwrap().to_string();
    run(&mut s, "sketch.pattern.rectangular", json!({"entities": [&group], "count": 2, "spacing": 950_000_000.0}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"width": 10, "length": 10, "height": 10}));
    let before_edit = s.undo.len();
    run(&mut s, "sketch.edit", json!({"sketch": 1}));
    run(&mut s, "sketch.group.open", json!({"group": &group}));
    run(&mut s, "sketch.line", json!({"points": [[0, 5], [10, 5]], "ids": ["replacement"]}));
    remove_original_line(&mut s);
    run(&mut s, "sketch.line", json!({"points": [[100_000_000.0, 0], [100_000_010.0, 0]], "ids": ["far"]}));
    run(&mut s, "sketch.delete", json!({"entities": ["far"]}));
    // Starting another tool keeps individual changes from the edit in the history.
    run(&mut s, "solid.box", json!({"width": 5, "length": 5, "height": 5}));
    assert!(s.active_sketch.is_none());
    assert!(s.undo.len() > before_edit + 1);
    while s.undo.len() > before_edit {
        run(&mut s, "edit.undo", json!({}));
        assert!(s.active_sketch.is_none());
        let sk = s.doc.sketch(1).unwrap();
        assert!(sk.open_group_now().is_none());
        assert_eq!(sk.patterns.len(), 1);
        assert_eq!(sk.groups.len(), 2);
    }
    assert_eq!(s.doc.sketch(1).unwrap().groups[0].curves, ["original"]);
}

/// What the last feature built: the volumes of the bodies, its error and its warning.
fn last_built(s: &Session) -> (Vec<f64>, Option<String>, Option<String>) {
    let built = s.model.result(s.doc.features.last().unwrap().id).unwrap();
    let volumes = s.model.state().bodies.iter().map(|body| body.body.volume_at(1e-9).unwrap()).collect();
    (volumes, built.error.clone(), built.warning.clone())
}

/// A feature keeps the region it was picked on when a parameter changes the number of copies in a
/// sketch pattern along its outline or in its holes (#29098). More copies need no warning. Fewer
/// give one that names the curves that are gone, since the pick cannot tell a copy from a curve
/// somebody deleted. Back at 10 the copies are new curves, so holes keep that warning (an outline is
/// not found then). Before, a disc with notches picked with 10 of them kept 10 at a count of 13 (the
/// new ones were filled in), and failed at 3.
///
/// The notches are circles of radius 2 centred on the disc's rim (radius 20). Each takes off the
/// lens of the two circles, whose centres are 20 apart:
/// 4 acos(1/20) + 400 acos(199/200) - sqrt(2 * 2 * 38 * 42) / 2. The holes, of radius 1.5, take off
/// 2.25 π each, from the disc and from an ellipse with half axes 30 and 20.
#[test]
fn an_extrude_keeps_its_region_when_a_sketch_pattern_gets_more_or_fewer_copies() {
    use std::f64::consts::PI;
    let lens = 4.0 * 0.05f64.det_acos() + 400.0 * 0.995f64.det_acos() - 0.5 * (2.0f64 * 2.0 * 38.0 * 42.0).sqrt();
    let hole = 2.25 * PI;
    let disc = |s: &mut Session| {
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20, "id": "rim"}));
    };
    let ellipse = |s: &mut Session| {
        run(s, "sketch.ellipse", json!({"center": [0, 0], "major": [30, 0], "minor_radius": 20}));
    };
    type Outline<'a> = &'a dyn Fn(&mut Session);
    let notch = json!({"center": [20, 0], "radius": 2, "id": "seed"});
    let cases: [(&str, Outline, f64, serde_json::Value, f64); 4] = [
        ("notched disc", &disc, 400.0 * PI, notch.clone(), lens),
        ("disc with grouped notches", &disc, 400.0 * PI, notch, lens),
        ("disc with holes", &disc, 400.0 * PI, json!({"center": [14, 0], "radius": 1.5, "id": "seed"}), hole),
        ("ellipse with holes", &ellipse, 600.0 * PI, json!({"center": [14, 0], "radius": 1.5, "id": "seed"}), hole),
    ];
    for (name, outline, whole, seed, each) in cases {
        let mut s = new_sketch();
        run(&mut s, "parameters.add", json!({"name": "Teeth", "expression": "10", "unit": ""}));
        outline(&mut s);
        run(&mut s, "sketch.circle.center", seed);
        let grouped = name.contains("grouped").then(|| run(&mut s, "sketch.group.make", json!({"curves": ["seed"], "scale": "fixed"})));
        let entity = grouped.map_or_else(|| json!("seed"), |made| made["group"].clone());
        run(&mut s, "sketch.pattern.circular", json!({"entities": [entity], "center": [0, 0], "count": "Teeth"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"profiles": [{"point": [0, 0]}], "distance": 5}));
        let back = name.contains("with holes").then_some((10, true));
        for (count, said) in [(10, false), (13, false), (24, false), (10, false), (7, true), (3, true)].into_iter().chain(back) {
            run(&mut s, "parameters.change", json!({"name": "Teeth", "expression": count.to_string()}));
            let (volumes, error, warning) = last_built(&s);
            assert_eq!((error, volumes.len()), (None, 1), "{name}, {count} copies");
            // A pick of the disc with holes is saved by its rim alone, which has not changed.
            let said = said && name != "disc with holes";
            assert_eq!(warning.is_some_and(|text| text.contains("`c9` no longer on it")), said, "{name}, {count} copies");
            let want = 5.0 * (whole - f64::from(count) * each);
            assert!((volumes[0] - want).abs() < 1e-6 * want, "{name}, {count} copies: {volumes:?} mm³, {want} by hand");
        }
    }
}

/// A line across a notched disc, deleted: the notches of the other half would come in, and the whole
/// disc is not the half that was picked, so the extrude fails and builds nothing (#29098). The lower
/// part, 1 mm thick, is the disc of radius 20 below y = 5 less six lenses: 789.32 mm³.
#[test]
fn a_line_deleted_between_two_halves_of_a_notched_disc_does_not_build_the_whole_disc() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20, "id": "rim"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "radius": 2, "id": "seed"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 5], [30, 5]], "ids": ["across"]}));
    run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": [0, 0], "count": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"profiles": [{"point": [0, -5]}], "distance": 1}));
    let (volumes, error, warning) = last_built(&s);
    assert_eq!((volumes.len(), error, warning), (1, None, None));
    assert!((volumes[0] - 789.32).abs() < 0.01, "{volumes:?}");

    run(&mut s, "sketch.edit", json!({"sketch": "Sketch1"}));
    run(&mut s, "sketch.delete", json!({"entities": ["across"]}));
    run(&mut s, "sketch.finish", json!({}));
    let (volumes, error, _) = last_built(&s);
    assert!(volumes.is_empty(), "{volumes:?}");
    assert!(error.is_some_and(|text| text.contains("is bounded by exactly the curves")));
}

/// A deleted curve that is no copy, where no copy comes in: the extrude takes the region that is
/// left and names the curve, for it may not be what was wanted (#29098). First the middle hole of an
/// ellipse (half axes 30 and 20, the hole of radius 3) beside a patterned circle that is not on it:
/// 600 π - 9 π, then 600 π. Then the line across a disc of radius 20 with all four notches on the
/// picked side: the whole disc less four lenses, 1256.64 - 4 * 6.15 = 1232.04 mm³.
#[test]
fn a_deleted_curve_beside_a_sketch_pattern_is_named_when_an_extrude_goes_on_without_it() {
    use std::f64::consts::PI;
    let mut plate = new_sketch();
    run(&mut plate, "sketch.ellipse", json!({"center": [0, 0], "major": [30, 0], "minor_radius": 20}));
    run(&mut plate, "sketch.circle.center", json!({"center": [0, 0], "radius": 3, "id": "gone"}));
    run(&mut plate, "sketch.circle.center", json!({"center": [60, 0], "radius": 1.5, "id": "seed"}));
    run(&mut plate, "sketch.pattern.circular", json!({"entities": ["seed"], "center": [0, 0], "count": 10}));

    let mut disc = new_sketch();
    run(&mut disc, "sketch.circle.center", json!({"center": [0, 0], "radius": 20, "id": "rim"}));
    run(&mut disc, "sketch.circle.center", json!({"center": [20, 0], "radius": 2, "id": "seed"}));
    run(&mut disc, "sketch.line", json!({"points": [[-30, -5], [30, -5]], "ids": ["gone"]}));
    run(&mut disc, "sketch.pattern.circular", json!({"entities": ["seed"], "center": [0, 0], "count": 4, "angle": 180}));

    for (name, mut s, before, after) in [("ellipse", plate, Some(591.0 * PI), 600.0 * PI), ("disc", disc, None, 1232.04)] {
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"profiles": [{"point": [10, 0]}], "distance": 1}));
        let (volumes, error, warning) = last_built(&s);
        assert_eq!((volumes.len(), error, warning), (1, None, None), "{name}");
        assert!(before.is_none_or(|want| (volumes[0] - want).abs() < 1e-6 * want), "{name}: {volumes:?}");

        run(&mut s, "sketch.edit", json!({"sketch": "Sketch1"}));
        run(&mut s, "sketch.delete", json!({"entities": ["gone"]}));
        run(&mut s, "sketch.finish", json!({}));
        let (volumes, error, warning) = last_built(&s);
        assert_eq!((volumes.len(), error), (1, None), "{name}");
        assert!((volumes[0] - after).abs() < 0.01, "{name}: {volumes:?}, {after} by hand");
        assert!(warning.as_ref().is_some_and(|text| text.contains("(`gone` no longer on it)")), "{name}: {warning:?}");
    }
}
