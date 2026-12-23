use super::*;
use solidcraft_derive::json;

/// A barrel joined under a plate's back edge, its ends flush with the sides of the leaf it hangs
/// from (#827 without its fillets): the join is exact, so the command's reply carries no warning,
/// and the barrel's ends stay in the leaf's sides.
#[test]
fn a_barrel_joined_between_the_sides_of_a_leaf_is_exact() {
    let mut session = Session::default();
    run(&mut session, "solid.box", json!({"length": 40, "width": 20, "height": 6, "corner": [0, 0, 5], "body_name": "Plate"}));
    run(&mut session, "solid.box", json!({"length": 14, "width": 10, "height": 6, "corner": [10, 10, 0], "operation": "join", "targets": ["Plate"]}));
    let reply = run(
        &mut session,
        "solid.cylinder",
        json!({"radius": 5, "height": 14, "axis": "X", "base": [10, 20, 0], "operation": "join", "targets": ["Plate"]}),
    );
    assert!(reply["warning"].is_null(), "{reply}");
    let state = session.model.state();
    let plate = &state.body("Plate").unwrap().body;
    assert_eq!(plate.shell_count(), 1);
    assert!(plate.validity().is_empty(), "{:?}", plate.validity());
    // Every edge ends on a level along x of the plate, the leaf or the barrel.
    for edge in plate.edges(1e-3).unwrap() {
        for p in [edge.points.first(), edge.points.last()].into_iter().flatten() {
            assert!([0., 10., 24., 40.].iter().any(|x| (p.x - x).abs() < 1e-9), "an edge ends at {p:?}");
        }
    }
    // A quarter of the barrel lies in the leaf.
    let expected = 5500. + 0.75 * PI * 25. * 14.;
    let actual = plate.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume;
    assert!(rel(actual, expected) < 1e-5, "{actual} vs {expected}");
}

/// #38227: four rods of radius 2 and length 20, their level axes turned half a degree from one
/// to the next, joined one at a time: the fourth join gave the fourth rod alone, with no
/// message. At each height the rods cut four rectangles 20 long; the area of their union,
/// integrated over the height (Simpson's rule in the angle of the circle), is 259.784425,
/// 268.263178 and 276.761183 for two, three and four rods.
#[test]
fn four_nearly_coplanar_rods_joined_in_turn_keep_their_material() {
    let rods: [([f64; 3], [f64; 3]); 4] = [
        ([-1.567_280_050_326_156_6, 14.911_673_600_635_213, 24.089_991_141_275_76], [-0.994_521_895_368_273_2, -0.104_528_463_267_654_54, 0.0]),
        ([-1.697_515_297_432_162, 14.898_900_552_125_38, 24.089_993_598_526_79], [-0.993_571_855_676_587_2, -0.113_203_213_767_909_01, 0.0]),
        ([-1.827_613_421_163_259_8, 14.884_716_838_369_858, 24.089_995_486_012_096], [-0.992_546_151_641_322_4, -0.121_869_343_405_143_95, 0.0]),
        ([-1.957_561_707_107_690_7, 14.869_157_387_676_776, 24.089_996_906_220_733], [-0.991_444_861_373_810_7, -0.130_526_192_220_049_3, 0.0]),
    ];
    let make = |session: &mut Session, i: usize| {
        let (base, axis) = rods[i];
        run(
            session,
            "solid.cylinder",
            json!({"diameter": 4, "height": 20, "base": base, "axis": axis, "operation": "new", "body_name": format!("Rod{i}")}),
        );
    };
    let mut session = Session::default();
    for i in 0..4 {
        make(&mut session, i);
    }
    // All four in one command: the whole union, or a refusal.
    let all = session.execute("solid.combine", &json!({"target": "Rod0", "tools": ["Rod1", "Rod2", "Rod3"], "operation": "join"}));
    if all.is_ok() {
        let got = volume(&mut session);
        assert!(rel(got, 276.761_183) < 1e-6, "all at once: {got}");
    }
    let mut session = Session::default();
    make(&mut session, 0);
    for (i, want) in [(1, 259.784_425), (2, 268.263_178), (3, 276.761_183)] {
        make(&mut session, i);
        run(&mut session, "solid.combine", json!({"target": "Rod0", "tools": [format!("Rod{i}")], "operation": "join"}));
        let got = volume(&mut session);
        assert!(rel(got, want) < 1e-6, "{i}: {got} vs {want}");
    }
}
