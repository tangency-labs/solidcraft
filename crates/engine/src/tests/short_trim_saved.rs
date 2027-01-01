use super::*;

/// What 0.70.0 measured, for parts whose build traces a curve onto a face along its boundary. The
/// boundary fix-up of #35013 cannot prove these traces inside the face; refused for that, the parts
/// were lost (#38109). They are traced as in 0.70.0, so they measure what they measured there.
fn as_in_0_70_0(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    assert_eq!((m["body_count"].as_u64(), m["total"]["faces"].as_u64()), (Some(1), Some(faces)), "{when}: {m}");
    let got = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, volume) < 1e-9, "{when}: {got} against {volume}");
}

/// A block lofted to a circle that touches two of its sides, hollowed to a wall of `t`.
fn hollow(t: f64) -> Session {
    let mut s = Session::default();
    let on = |x: f64| json!({"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "solid.box", json!({"corner": [-10, 0, 0], "length": 10, "width": 17.586, "height": 15.392, "body_name": "A"}));
    run(&mut s, "sketch.create", json!({"plane": on(0.0), "name": "R"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [17.586, 15.392]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": on(7.705), "name": "O"}));
    run(&mut s, "sketch.circle.center", json!({"center": [8.793, 7.696], "radius": 7.696}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "R"}, {"sketch": "O"}], "operation": "join", "targets": ["A"]}));
    if t > 0.0 {
        run(&mut s, "solid.shell", json!({"faces": [], "body": "A", "thickness": t}));
    }
    s
}

/// The wall's volume grows with its thickness by the area of the cavity: the part's area less that
/// of the solid. The difference quotient's own error is of the order of the step squared.
#[test]
fn a_block_lofted_to_a_circle_touching_its_sides_is_hollowed() {
    let measured = |t: f64| {
        let mut s = hollow(t);
        let m = run(&mut s, "inspect.measure", json!({}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{t}: {:?}", s.model.results);
        (m["total"]["volume_mm3"].as_f64().unwrap(), m["total"]["area_mm2"].as_f64().unwrap())
    };
    let (thin, wall, thick) = (measured(0.995), measured(1.0), measured(1.005));
    let cavity = wall.1 - measured(0.0).1;
    let growth = (thick.0 - thin.0) / 0.01;
    assert!(rel(growth, cavity) < 2e-3, "{growth} against {cavity}");
    as_in_0_70_0(&mut hollow(1.0), "a wall of 1", 1387.8504458750201, 20);
}

/// A 20 mm cube with one upright edge chamfered by 0.3: the chamfer's two upright edges and its top
/// edge rounded by 0.526 in one Fillet. The two upright rounds all but meet on the chamfer (0.3 √2
/// wide), which leaves little of the top edge's round. The top edge is rounded too: without its
/// round (0.6 mm²) the part would have 7 faces and 0.015 mm³ more.
#[test]
fn a_narrow_chamfers_three_edges_are_rounded_together() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 20, 10]], "distance": 0.3}));
    run(&mut s, "solid.fillet", json!({"edges": [[0.3, 20, 12.76], [0, 19.7, 12.76], [0.15, 19.85, 20]], "radius": 0.526}));
    as_in_0_70_0(&mut s, "0.526", 7998.827114918674, 9);
}

/// A face beside a round of varying radius, pushed out and pulled in: a prism's round, a round with a
/// radius set part way along, and one in an inner corner.
#[test]
fn a_face_beside_a_varying_round_is_pressed_and_pulled() {
    let block = |a: f64, b: f64, h: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": a, "width": b, "height": h, "body_name": "P"}));
        s
    };
    let round = |s: &mut Session, edge: [f64; 3], start: [f64; 3], from: f64, to: f64, mid: Value| {
        run(
            s,
            "solid.fillet",
            json!({"edges": [edge], "type": "variable", "start": start, "radius": from, "radius2": to, "mid": mid, "tangent_chain": false}),
        );
    };
    let mut s = block(52.78, 37.05, 42.91);
    round(&mut s, [0.0, 0.0, 21.455], [0.0; 3], 2.508, 3.28, json!([]));
    run(&mut s, "solid.press_pull", json!({"face": [15.834, 12.9675, 0], "distance": 2.622}));
    as_in_0_70_0(&mut s, "pushed out", 88956.66854136146, 8);

    let mut s = block(45.84, 25.07, 51.31);
    round(&mut s, [0.0, 0.0, 25.655], [0.0; 3], 1.11, 1.414, json!([[0.4, 5.197]]));
    run(&mut s, "solid.press_pull", json!({"face": [13.752, 8.7745, 0], "distance": -0.41}));
    as_in_0_70_0(&mut s, "pulled in, a radius set part way", 58365.882430662925, 8);

    let mut s = block(44.56, 39.59, 44.57);
    run(
        &mut s,
        "solid.box",
        json!({"corner": [22.28, 19.795, -1], "length": 44.56, "width": 39.59, "height": 46.57, "operation": "cut", "targets": ["P"]}),
    );
    round(&mut s, [22.28, 19.795, 22.285], [22.28, 19.795, 0.0], 2.859, 1.244, json!([]));
    run(&mut s, "solid.press_pull", json!({"face": [13.368, 13.8565, 44.57], "distance": 1.497}));
    as_in_0_70_0(&mut s, "pushed out, an inner corner", 60993.958836955935, 10);
}

/// The volume (mm³) of `tool`, named `T`, swept by a turn of `angle` round the z axis.
fn swept(tool: (&str, Value), angle: &str, origin: Value) -> f64 {
    let mut s = Session::default();
    run(&mut s, tool.0, tool.1);
    run(&mut s, "solid.solid_sweep", json!({"tool": "T", "motion": "turn", "angle": angle, "axis": [0, 0, 1], "origin": origin, "body_name": "S"}));
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["S"]}));
    m["total"]["volume_mm3"].as_f64().unwrap()
}

/// A bar beside the axis it is turned round by 1e-10 mm, and a cone turned round a point far below it.
/// The bar sweeps the ring sector `θ (r₁² − r₀²) / 2` of its section, a circle of radius 3, and the
/// two half ends.
#[test]
fn a_tool_turned_almost_through_its_axis_is_joined() {
    let bar =
        ("solid.cylinder", json!({"base": [10, 1e-10, 0], "axis": [1, 0, 0], "radius": 3, "height": 8, "operation": "new_body", "body_name": "T"}));
    let got = swept(bar, "30 deg", json!([0, 0, 0]));
    assert!(rel(got, 590.9959236) < 1e-9, "the bar: {got}");
    let cone = (
        "solid.cone",
        json!({"base": [11.235195276038384, 0, -7.7941253280522], "axis": [0.8216471765767259, 0, -0.5699964186058495], "radius": 2.01188, "top_radius": 0.81187, "height": 2.35468, "operation": "new_body", "body_name": "T"}),
    );
    let got = swept(cone, "-60.49 deg", json!([0, 0, 1e6]));
    assert!(rel(got, 100.63634961090537) < 3e-4, "the cone: {got}");
}

/// Turned tools with a wall whose short trims are proved by no trace, so that the base tracer makes them.
/// At height z the tool reaches the radius r over the angle `2 acos(x / r)`, x the least of its section
/// with that radius, and the sweep over the turn's angle more: the volumes are that integrated over r and z
/// (its error falls as the step; extrapolated to 1e-6), and for the box `h (l w + θ (x₁² + y₁² − x₀² − y₀²) / 2)`.
#[test]
fn a_turned_tool_with_unproved_trims_is_joined() {
    let cone = |base: Value, axis: Value, radius: f64, top: f64, height: f64| {
        (
            "solid.cone",
            json!({"base": base, "axis": axis, "radius": radius, "top_radius": top, "height": height, "operation": "new_body", "body_name": "T"}),
        )
    };
    let tilted = cone(json!([19.1613, -1e-10, 0]), json!([0.982082923, 0, 0.188449284]), 3.1594, 2.3237387, 5.3052);
    let got = swept(tilted, "51.9334 deg", json!([0, 0, 1e6]));
    assert!(rel(got, 705.025) < 1e-5, "the tilted cone: {got}");
    let level = cone(json!([5.2683, 1e-7, 0]), json!([1, 0, 0]), 3.0, 1.4373, 2.8553);
    let got = swept(level, "-73.2712 deg", json!([0, 0, 1000]));
    assert!(rel(got, 154.6978) < 1e-5, "the level cone: {got}");
    let long = cone(
        json!([13.100110795490599, 9.900787537538938e-11, 1.507599648469375]),
        json!([0.9711140843097019, 0, 0.23861566431256992]),
        1.830239483658251,
        1.1173060509873303,
        8.16879374787558,
    );
    let got = swept(long, "126.42 deg", json!([0, 0, 0]));
    assert!(rel(got, 948.572) < 1e-5, "the long cone: {got}");
    let block = (
        "solid.box",
        json!({"corner": [15.772479398299465, 7.630778127093308e-9, 0], "length": 7.730037942845403, "width": 3.041070919025058, "height": 3.6653459764470417, "operation": "new_body", "body_name": "T"}),
    );
    let got = swept(block, "-194.02 deg", json!([0, 0, 1e6]));
    assert!(rel(got, 2027.6684910) < 1e-6, "the box: {got}");
}

/// A box across the plane through the axis, turned by 92°. Its far side bulges over
/// `r₂² acos(x₁ / r₂) − x₁ d`, `r₂² = x₁² + d²`, d the nearer of its two sides: the volume is
/// `h (l w + that + θ (x₁² + y₁² − x₀²) / 2)`. With "Certify geometry" off, as in the app: with it on,
/// the sweep is refused.
#[test]
fn a_box_turned_across_its_axis_plane_keeps_its_faces_in_order() {
    let block = (
        "solid.box",
        json!({"corner": [19.627, -1.1774, -1.3683], "length": 2.8002, "width": 2.7366, "height": 2.7366, "operation": "new_body", "body_name": "T"}),
    );
    let got = crate::kernel::rigor::following_designs(|| swept(block, "-92.2109 deg", json!([0, 0, 1e6])));
    assert!(rel(got, 285.7789385) < 1e-6, "{got}");
}

/// `shell-of-block-lofted-to-circle-0.70.0.sc`, saved by SolidCraft 0.70.0: the part of
/// [`a_block_lofted_to_a_circle_touching_its_sides_is_hollowed`] with a wall of 1. It opens and rebuilds
/// as saved, with nothing said, and takes a thicker wall: that adds 0.005 of the cavity's area.
#[test]
fn a_hollowed_loft_saved_by_0_70_0_opens_as_saved_and_takes_a_thicker_wall() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-of-block-lofted-to-circle-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    as_in_0_70_0(&mut s, "as saved", 1387.8504458750201, 20);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    as_in_0_70_0(&mut s, "rebuilt", 1387.8504458750201, 20);
    let area = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["area_mm2"].as_f64().unwrap();
    let cavity = area(&mut s) - area(&mut hollow(0.0));
    run(&mut s, "timeline.edit", json!({"feature": "Shell1", "set": {"thickness": "1.005 mm"}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let grown = volume(&mut s) - 1387.8504458750201;
    assert!(rel(grown, 0.005 * cavity) < 5e-3, "{grown} against {}", 0.005 * cavity);
}

/// `turned-cone-cut-0.72.0.sc`, saved by SolidCraft 0.72.0: a cone turned round an axis beside it, and a slab
/// cut out of what it sweeps. It opens and rebuilds as saved, with nothing said, and takes a hole: main's
/// trims of the swept walls are sound, so they are kept.
#[test]
fn a_turned_cone_cut_and_saved_by_0_72_0_opens_as_saved_and_takes_a_hole() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/turned-cone-cut-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let as_saved = |s: &mut Session, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!((m["body_count"].as_u64(), m["total"]["faces"].as_u64()), (Some(3), Some(19)), "{when}: {m}");
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, 1192.537790284569) < 1e-9, "{when}: {got}");
    };
    as_saved(&mut s, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    as_saved(&mut s, "rebuilt");
    run(&mut s, "solid.cylinder", json!({"base": [10.5655, 0.3, -40], "radius": 0.35, "height": 80, "operation": "cut", "targets": ["S"]}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(volume(&mut s) < 1192.0);
}
