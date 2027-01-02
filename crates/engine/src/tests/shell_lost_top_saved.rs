use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// `shell-lost-top-0.69.0.sc` and `shell-lost-top-0.70.0.sc`, saved by SolidCraft 0.69.0 and 0.70.0
/// (`solidcraft-cli run --save`): the part of #37404, a 24 x 16 x 14 block with a slot through its front and one along the bottom that
/// leaves a thin leg, shelled by 2.7 with the top open. Both left the open hollow (612.468)
/// solid: 4590.544 where 3978.076 is left by hand. Opened, it is shown as saved and said to come
/// out differently; undo shows the rebuild, with that hollow.
#[test]
fn a_shell_left_solid_under_its_opening_says_so_when_opened() {
    for version in ["0.69.0", "0.70.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/shell-lost-top-{version}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let got = volume(&mut s);
        assert!((got - 4590.544).abs() < 1e-6, "{version}, as saved: {got}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("Slotted") && said.contains("came out differently"), "{version}: {said}");
        let got = volume(&mut s);
        assert!((got - 4590.544).abs() < 1e-6, "{version}, kept: {got}");
        run(&mut s, "edit.undo", json!({}));
        let got = volume(&mut s);
        assert!((got - 3978.076).abs() < 1e-6, "{version}, rebuilt: {got}");
    }
}

/// Runs `commands` and then shells body `A` by `wall`, open at the point `open`: the volume the
/// shell takes out, or `None` where it is refused.
fn hollow(commands: &[(&str, Value)], open: [f64; 3], wall: f64) -> Option<f64> {
    let mut s = Session::default();
    for (name, params) in commands {
        run(&mut s, name, params.clone());
    }
    let whole = volume(&mut s);
    s.execute("solid.shell", &json!({"body":"A","faces":[open],"thickness":wall})).ok()?;
    Some(whole - volume(&mut s))
}

/// The first part's merge does not close a pocket of its hollow, 7.66 of 3167.592 mm3, and it was
/// left solid without a word: the shell is whole or refused. The volume is that of the block's
/// inset less each cut grown by the wall.
///
/// The second is right with 742.270 mm3, and stays so. The point picks the top of the narrow
/// strip left of its notches, where two walls meet, so no opening shows and the rest of the top
/// keeps its wall. The tip of the second notch lies inside the third, so it leaves no corner in the
/// wall.
#[test]
fn a_shell_that_loses_a_pocket_of_its_hollow_is_refused() {
    let holes = [
        ("solid.box", json!({"corner":[0,0,0],"length":23.39,"width":18.37,"height":19.32,"operation":"new","body_name":"A"})),
        ("solid.box", json!({"corner":[15.86,-20,-20],"length":6.49,"width":58.37,"height":25.21,"operation":"cut","targets":["A"]})),
        ("solid.cylinder", json!({"base":[7.75,-20,9.79],"axis":"Y","radius":1.81,"height":31.96,"operation":"cut","targets":["A"]})),
        ("solid.cylinder", json!({"base":[10.06,-20,4.32],"axis":"Y","radius":1.73,"height":58.37,"operation":"cut","targets":["A"]})),
    ];
    let outlines = [
        json!([[0, 0], [10.912955242754698, -0.5332317424243966], [11.596630901495605, 17.78482432512981], [-0.726145554566405, 16.932697763722526]]),
        json!([[4.692999135817516, 13.066054956322668], [-8.402930155343137, 98.46779168339935], [-20.161105999398696, 95.81406676281637]]),
        json!([[2.7624142913505034, 9.958165105176048], [-16.376126719456277, -74.2954772373225], [-4.464031081966652, -76.13909668209836]]),
        json!([[5.460144824718563, 10.639286097163575], [-76.70307671457394, 37.36315232727967], [-74.65830455984913, -21.702545455988485]]),
    ];
    let mut notches = Vec::new();
    for (i, points) in outlines.into_iter().enumerate() {
        let (z, name) = (if i == 0 { 0.0 } else { 5.104 }, format!("S{i}"));
        notches.push(("sketch.create", json!({"plane":{"origin":[0,0,z],"x_dir":[1,0,0],"y_dir":[0,1,0]},"name":name})));
        notches.push(("sketch.line", json!({"points":points,"closed":true})));
        notches.push((
            "solid.extrude",
            if i == 0 {
                json!({"sketch":name,"distance":12.76,"operation":"new","body_name":"A"})
            } else {
                json!({"sketch":name,"distance":38.28,"operation":"cut","targets":["A"]})
            },
        ));
    }
    if let Some(got) = hollow(&holes, [20.191866416856527, 12.932747584628798, 19.32], 2.04) {
        assert!((got - 3167.592).abs() < 2e-3, "hollow {got}");
    }
    let got = hollow(&notches, [0.8670277918759961, 7.8400631471074895, 12.76], 1.44).expect("a right shell is built");
    assert!((got - 742.270).abs() < 2e-3, "hollow {got}");
}

/// A 24 x 18 x 12 block with a slot that leaves a leg of 2.46 at one end and a round hole near the
/// other, whose wall ends 0.024 past the open top (#37585). It parts the hollow there, and the piece
/// in the corner between the hole and the side, 6.36 of 1569.890 mm3, was left solid without a
/// word: the shell is whole or refused. The volume is an integral over the section.
#[test]
fn a_shell_that_loses_the_corner_beside_a_hole_under_its_opening_is_refused() {
    let commands = [
        ("solid.box", json!({"corner":[0,0,0],"length":24,"width":18,"height":12,"operation":"new","body_name":"A"})),
        ("solid.box", json!({"corner":[15.54,0,0],"length":6,"width":18,"height":5,"operation":"cut"})),
        ("solid.box", json!({"corner":[6,0,0],"length":3,"width":18,"height":2,"operation":"cut"})),
        (
            "solid.cylinder",
            json!({"base":[4.089860954194599,-1,8.270705534935704],"radius":1.8532184600375419,"height":20,"axis":[0,1,0],"operation":"cut"}),
        ),
    ];
    if let Some(got) = hollow(&commands, [0.05, 9.0, 12.0], 1.9) {
        assert!((got - 1569.890).abs() < 0.02, "hollow {got}");
    }
}

/// `block` (length, width, height) about the z axis with the given upright edges rounded, less
/// turned slots as (length, width, angle, place): body `A`.
fn slotted(block: [f64; 3], (corners, radius): (&[[f64; 2]], f64), slots: &[(f64, f64, f64, [f64; 3])]) -> Session {
    let [l, w, h] = block;
    let edges: Vec<[f64; 3]> = corners.iter().map(|&[x, y]| [x * l / 2.0, y * w / 2.0, h / 2.0]).collect();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[-l / 2.0,-w / 2.0,0],"length":l,"width":w,"height":h,"operation":"new","body_name":"A"}));
    run(&mut s, "solid.fillet", json!({"edges":edges,"radius":radius}));
    for (i, &(length, width, angle, at)) in slots.iter().enumerate() {
        let name = format!("T{i}");
        run(
            &mut s,
            "solid.box",
            json!({"corner":[-length / 2.0,-width / 2.0,0],"length":length,"width":width,"height":h + 3.0,"operation":"new","body_name":name}),
        );
        run(&mut s, "solid.move", json!({"bodies":[name],"origin":[0,0,0],"axis":[0,0,1],"angle":angle,"translate":at}));
        run(&mut s, "solid.combine", json!({"target":"A","tools":[name],"operation":"cut"}));
    }
    s
}

/// A 42.814 x 25.786 x 16.599 block with its upright edges rounded 9.269 and three turned slots, one
/// of them blind, shelled 2.51 with a round and the top open. A bit of 13.254 mm3 too many was cut
/// out off a corner of the blind slot, and left 2.344 there without a word: right or refused.
/// The volume is that of the block's inset less each slot grown by the wall, layer by layer.
#[test]
fn a_shell_does_not_come_nearer_than_its_wall_to_a_blind_slot() {
    let slots = [
        (5.564, 5.136, 43.103, [6.293658, -6.162854, -1.0]),
        (20.245, 7.06, 116.32, [-13.101084, -7.787372, -1.0]),
        (5.451, 3.381, 122.679, [1.92663, -2.655958, 4.874]),
    ];
    let corners = [[1.0, 1.0], [1.0, -1.0], [-1.0, 1.0], [-1.0, -1.0]];
    let mut s = slotted([42.814, 25.786, 16.599], (&corners, 9.269), &slots);
    let faces = json!([[18.69217275481811, -10.17817275481811, 8.2995], [15.845600000000001, -7.331600000000001, 16.599]]);
    if s.execute("solid.shell", &json!({"body":"A","faces":faces,"thickness":2.51})).is_ok() {
        let got = volume(&mut s);
        assert!((got - 8010.653).abs() < 0.01, "{got}");
    }
}

/// Two blocks with slots, shelled with a flat side open that upright rounds run into. The wall
/// round such a round thins out to nothing at the open side, and that is no hollow inside the wall.
/// The first was refused, the second built with part of its hollow solid. The volumes are the
/// block's inset less each slot grown by the wall, layer by layer.
#[test]
fn a_shell_open_at_a_side_that_a_round_runs_into_is_built() {
    let corners = [[1.0, 1.0], [1.0, -1.0], [-1.0, 1.0], [-1.0, -1.0]];
    let slots = [(11.785, 4.579, 135.791, [4.954399, -2.07042, 7.546]), (23.433, 5.275, 131.101, [-10.241308, 1.91357, -1.0])];
    let mut s = slotted([33.251, 31.37, 11.276], (&corners, 5.104), &slots);
    run(&mut s, "solid.shell", json!({"body":"A","faces":[[16.6255, 4.0145, 5.638]],"thickness":1.0}));
    let got = volume(&mut s);
    assert!((got - 3205.974).abs() < 0.01, "{got}");

    let slots = [(6.305, 4.942, 136.958, [-8.883735, 8.524032, -1.0]), (13.505, 3.33, 144.661, [-2.306654, -3.729264, -1.0])];
    let mut s = slotted([31.171, 22.198, 13.533], (&[[1.0, -1.0]], 4.062), &slots);
    run(&mut s, "solid.shell", json!({"body":"A","faces":[[15.5855, 4.534, 6.7665]],"thickness":2.0}));
    let got = volume(&mut s);
    assert!((got - 4909.677).abs() < 0.01, "{got}");
}

/// A 20 x 22 x 19 block with three slots, one inner edge chamfered 0.5, shelled 2 with the end wall of
/// a slot open. Past that wall the hollow opens square beside the slot's roof and side: refused as
/// nearer than the wall, and 7799.125 with the hollow solid before that. Without the chamfer 4175 is
/// left by hand, from boxes alone. The chamfer leaves 0.125 more material, and its inset takes a
/// corner of legs 0.6716 more out over a length of 1: 4175 + 0.125 - 0.2255.
#[test]
fn a_shell_open_at_the_end_of_a_slot_is_built() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":20,"width":22,"height":19,"operation":"new","body_name":"A"}));
    run(&mut s, "solid.box", json!({"corner":[4,9,-3],"length":15,"width":3,"height":5,"operation":"cut","targets":["A"]}));
    run(&mut s, "solid.box", json!({"corner":[-2,3,0],"length":3,"width":13,"height":13,"operation":"cut","targets":["A"]}));
    run(&mut s, "solid.box", json!({"corner":[7,-3,-2],"length":10,"width":11,"height":5,"operation":"cut","targets":["A"]}));
    run(&mut s, "solid.chamfer", json!({"edges":[[0.5,3.0,13.0]],"distance":0.5}));
    run(&mut s, "solid.shell", json!({"body":"A","faces":[[17.0,4.0,1.5]],"thickness":2}));
    let got = volume(&mut s);
    assert!((got - 4174.8995).abs() < 0.01, "{got}");
}

/// `shell-cross-hole-at-rim-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`): a bar of
/// radius 20 and height 30 with a hole of radius 4 across it, 12 off its axis and 28 up, so that it cuts
/// the rim, shelled by 2 with the larger part of the top open (#40796). 0.73.0 left out the wall round
/// the hole: 9168.653. Opened, it is shown as saved and said to come out differently; undo shows it with
/// that wall, 9943.204 by integrating the sections, level by level.
#[test]
fn a_shell_0_73_0_left_without_its_wall_round_a_hole_at_the_rim_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-cross-hole-at-rim-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 9_168.653).abs() < 1e-2, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 9_168.653).abs() < 1e-2, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 9_943.204).abs() < 1e-2, "rebuilt: {got}");
}

/// `shell-lost-hollow-under-bosses-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`):
/// the block of #40635 with three bosses in a row and a pocket cut up from below, shelled by 2.01 with
/// its bottom open. 0.73.0 took out 46 mm3 of a hollow of 10,438.98 and said nothing. Each boss gets a
/// hollow of its own now (#18284), so the shell builds whole. Opened, the block is shown as saved, the
/// block is said to come out differently, and the block is kept; Undo shows the rebuild. By hand that is
/// the block without the shell less the whole hollow: 21,744.184 - 10,438.98 = 11,305.204 mm3.
#[test]
fn a_shell_left_solid_under_bosses_by_0_73_0_is_said_and_kept() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-lost-hollow-under-bosses-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 21_698.074).abs() < 1e-3, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    let got = volume(&mut s);
    assert!((got - 21_698.074).abs() < 1e-3, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - (21_744.184 - 10_438.98)).abs() < 0.01, "rebuilt: {got}");
}

/// `shell-rounded-tank-floor-too-high-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run
/// --save`): a cylinder of radius 30, 15 high, its top edge rounded 12, shelled 8 with its top open
/// (#43217). By hand the hollow is 324 π x 7. 0.76.0 left it 324 π x 4 and said nothing: 33,035.430.
/// This build refuses the shell. Opened, the tank is shown as saved, the shell is said not to
/// build, and the tank is kept; Undo shows it without the shell, 37,106.934 mm3 by hand.
#[test]
fn a_tank_shelled_with_its_floor_too_high_by_0_76_0_is_said_and_kept() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-rounded-tank-floor-too-high-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 33_035.430).abs() < 1e-2, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Shell1 can't be rebuilt in this version") && said.contains("The body as it was saved is kept"), "{said}");
    let got = volume(&mut s);
    assert!((got - 33_035.430).abs() < 1e-2, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 37_106.934).abs() < 1e-2, "without the shell: {got}");
}

/// `shell-domed-tank-floor-too-high-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run
/// --save`): a cylinder of radius 18 and height 6 under a ball of the same radius, cut flat at
/// z = 16 and shelled 6.4 from there (#43217). 0.76.0 left 14,489.662 mm3, the hollow's floor at
/// 12.4 and not at 6.4. Opened, the tank is shown as saved and said to come out differently; Undo
/// shows the rebuild, 12,227.715 by hand.
#[test]
fn a_domed_tank_shelled_with_its_floor_too_high_by_0_76_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-domed-tank-floor-too-high-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 14_489.662).abs() < 1e-2, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Tank") && said.contains("came out differently"), "{said}");
    let got = volume(&mut s);
    assert!((got - 14_489.662).abs() < 1e-2, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 12_227.715).abs() < 1e-2, "rebuilt: {got}");
}

/// `shell-holed-cone-without-its-wall-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run
/// --save`): a cone of radius 14 at the bottom and 6 at the top, 18 high, with a hole of radius 0.6
/// across it at y = -3 and z = 7, shelled 7 with its top open (#43193). With a wall round the hole
/// 0.005 mm3 of hollow is left, by thin slices. 0.76.0 left that wall out and took 78.426 without a
/// word: 5,854.368. This build refuses the shell. Opened, the cone is shown as saved, the shell is
/// said not to build, and the cone is kept; Undo shows it without the shell, 5,932.794.
#[test]
fn a_cone_shelled_into_the_hole_across_it_by_0_76_0_is_said_and_kept() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-holed-cone-without-its-wall-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 5_854.368).abs() < 1e-2, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Shell1 can't be rebuilt in this version") && said.contains("The body as it was saved is kept"), "{said}");
    let got = volume(&mut s);
    assert!((got - 5_854.368).abs() < 1e-2, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 5_932.794).abs() < 1e-2, "without the shell: {got}");
}

/// `shell-widening-tank-floor-too-high-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run
/// --save`): a cone of radius 14 at the bottom and 19.83 at the top, 20 high, its top edge rounded
/// 12.5, shelled 10 with its top open (#43457). By hand the hollow is 314.898, the opening's circle
/// of radius 3.166 down to 10. 0.76.0 stopped it at 14.002 and said nothing: 12,052.545. This build
/// refuses the shell. Opened, the tank is shown as saved, the shell is said not to build, and the
/// tank is kept; Undo shows it without the shell, 12,241.426 mm3 by hand.
#[test]
fn a_widening_tank_shelled_with_its_floor_too_high_by_0_76_0_is_said_and_kept() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-widening-tank-floor-too-high-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = volume(&mut s);
    assert!((got - 12_052.545).abs() < 1e-2, "as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Shell1 can't be rebuilt in this version") && said.contains("The body as it was saved is kept"), "{said}");
    let got = volume(&mut s);
    assert!((got - 12_052.545).abs() < 1e-2, "kept: {got}");
    run(&mut s, "edit.undo", json!({}));
    let got = volume(&mut s);
    assert!((got - 12_241.426).abs() < 1e-2, "without the shell: {got}");
}
