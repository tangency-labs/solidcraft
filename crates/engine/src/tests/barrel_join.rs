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

/// #38227: three level rods of radius 2.36 and length 15.4, about 30 degrees from one to the next,
/// their heights less than 0.0001 mm apart, joined in one command: united as a list they lose
/// material, so the join was refused; united one body at a time they are whole. At each height
/// the rods cut three rectangles 15.4 long; the area of their union, integrated over the height
/// (Simpson's rule in the angle of the circle, 1000 and 4000 steps agree to 1e-6), is 528.407645.
#[test]
fn three_nearly_level_rods_joined_in_one_command_keep_their_material() {
    let rods: [([f64; 3], [f64; 3]); 3] = [
        ([7.613_029_085_872_556, 1.154_031_255_061_349_4, 2.447_617_830_554_981e-5], [-0.988_705_076_087_344_9, -0.149_874_188_969_006_42, 0.0]),
        ([6.016_060_960_584_783, 4.805_934_926_580_645, 9.892_255_192_294_024e-5], [-0.781_306_618_257_763_9, -0.624_147_393_062_421_4, 0.0]),
        ([2.807_094_159_291_912_7, 7.170_092_215_646_13, 2.644_936_524_806_236_2e-5], [-0.364_557_683_024_923_75, -0.931_180_807_226_770_1, 0.0]),
    ];
    let mut session = Session::default();
    for (i, (base, axis)) in rods.iter().enumerate() {
        run(
            &mut session,
            "solid.cylinder",
            json!({"radius": 2.36, "height": 15.4, "base": base, "axis": axis, "operation": "new", "body_name": format!("Rod{i}")}),
        );
    }
    run(&mut session, "solid.combine", json!({"target": "Rod0", "tools": ["Rod1", "Rod2"], "operation": "join"}));
    let got = volume(&mut session);
    assert!(rel(got, 528.407_645) < 1e-6, "{got}");
}

/// The corners, radius, barrel height and barrel base x of two joins of a barrel along x onto a
/// triangular prism, 60 high, whose face along the barrel slopes by less than a ten-thousandth of
/// a millimetre from corner to corner. At the second corner the barrel passes the face by about a
/// millionth, so its two crossings of that corner's edge are under 0.01 apart (#37536).
type Grazing = ([[f64; 2]; 3], f64, f64, f64);
const GRAZING: [Grazing; 2] = [
    ([[-1.7013989, -11.0962461], [5.4349401, -11.0962619], [13.0311431, 4.6911518]], 11.096263, 21.732542, -5.701399),
    ([[-1.6083227, -5.6508139], [1.6559398, -5.6508803], [6.2721431, 3.962115]], 5.650882, 14.880466, -5.608323),
];

/// The joined volume by hand: the prism and the barrel, less their overlap. The overlap is the
/// part of the barrel's disc inside the triangle, times the triangle's length along x at each y.
/// That length is `k (y2 - y)`, where `k` is the difference of the two sides' x per y towards the
/// third corner (x2, y2), and the barrel reaches past the triangle on both ends. The integral of
/// `2 sqrt(r^2 - y^2) k (y2 - y)` from -r to y2, with `s = sqrt(r^2 - y2^2)`, is
/// `k (y2 (y2 s + r^2 asin(y2 / r) + r^2 pi / 2) + 2 s^3 / 3)`. The sliver of the disc past the
/// sloping face is under 1e-4 mm3.
fn grazing_volume((p, r, height, _): Grazing) -> f64 {
    let [[x0, y0], [x1, y1], [x2, y2]] = p;
    let triangle = ((x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0)).abs() / 2.0;
    let k = (x2 - x0) / (y2 - y0) - (x2 - x1) / (y2 - y1);
    let s = (r * r - y2 * y2).sqrt();
    let overlap = k * (y2 * (y2 * s + r * r * cad_geom::det::asin(y2 / r) + r * r * PI / 2.0) + 2.0 * s * s * s / 3.0);
    triangle * 60.0 + PI * r * r * height - overlap
}

fn grazing_barrel(session: &mut Session, (p, r, height, x): Grazing) {
    run(session, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(session, "sketch.line", json!({"points": p, "closed": true}));
    run(session, "sketch.finish", json!({}));
    run(session, "solid.extrude", json!({"sketch": "S", "distance": 60, "operation": "new", "body_name": "B"}));
    run(session, "solid.cylinder", json!({"radius": r, "height": height, "base": [x, 0, 25], "axis": [1, 0, 0], "operation": "join"}));
}

/// The body is valid and its mesh holds the volume `want`. A mesh within the chord 0.004 of the
/// barrel's side holds less than the body by at most 0.004 times that side's area, which is
/// 2 pi r height: 6.1 of 10855.9 mm3 for the larger barrel and 2.1 of 2297.0 for the smaller.
fn meshed_volume(session: &Session, want: f64) {
    let state = session.model.state();
    let body = &state.body("B").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(4e-3)).unwrap().measure().volume;
    assert!(rel(mesh, want) < 1e-3, "meshed {mesh} against {want}");
}

/// #37536: both joins build and mesh, and so does their neighbour: the first with its second
/// corner raised to lie 2e-6 inside the barrel, where the crossings are 0.013 apart.
#[test]
fn a_barrel_grazing_a_sloping_face_joins_and_meshes() {
    let mut neighbour = GRAZING[0];
    neighbour.0[1][1] = -11.096261;
    for case in [GRAZING[0], GRAZING[1], neighbour] {
        let mut session = Session::default();
        grazing_barrel(&mut session, case);
        let want = grazing_volume(case);
        let measured = run(&mut session, "inspect.measure", json!({}));
        let volume = measured["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < 1e-3, "{volume} against {want}");
        meshed_volume(&session, want);
    }
}

/// SolidCraft 0.69.0 saved `graze-cylinder-slope-join-0.69.0.sc` from the first of these joins.
/// It opens as saved, the rebuild finds the same body, and it meshes.
#[test]
fn a_grazing_barrel_join_saved_by_0_69_0_reopens_as_saved_and_meshes() {
    let want = grazing_volume(GRAZING[0]);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/graze-cylinder-slope-join-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!(opened.rechecking(), "the saved join must be rechecked");
    meshed_volume(&opened, want);
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same body: {said:?}");
    meshed_volume(&opened, want);
}
