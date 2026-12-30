use super::*;

/// The area of the one body named `name`.
fn area_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let mut found = bodies.iter().filter(|b| b["name"] == name).map(|b| b["area_mm2"].as_f64().unwrap());
    let area = found.next().unwrap_or_else(|| panic!("no body {name}: {m}"));
    assert!(found.next().is_none(), "two bodies {name}");
    area
}

/// The colours of the faces painted on the body named `name`.
fn painted(s: &Session, name: &str) -> Vec<[u8; 3]> {
    let state = s.model.state();
    s.doc.face_colors(state.body(name).unwrap()).into_iter().map(|(_, look)| look.color).collect()
}

/// #35723: `blend-surface-seam-in-a-rims-gap-0.69.0.sc`, saved by SolidCraft 0.69.0, holds an
/// imported tube (Tube, a STEP file of two half cylinders of radius 8 and 10 long, their axes
/// 1e-6 apart, so each vertex lies half way between the ends of the two arcs that meet there), a
/// cylinder of radius 8 whose bottom stands 10 above the tube (Upper), and a Blend Surface between
/// the two rims (Joint), its seam picked at the tube's vertex. The blend's first and last stations
/// then fall in the 1e-6 between the arcs' ends. 0.69.0 read them back along the last arc, so its
/// blend was folded, 680.11 mm². This build reads them at the vertex (the make family's pending
/// result version, `make-blend-surface-seam-in-a-rims-gap.txt`): both walls run straight up at
/// radius 8, so the blend is the cylinder between the rims, `2π · 8 · 10`.
///
/// Two later steps pick Joint's face: Grown, its offset by 0.02 (`2π · 8.02 · 10`), and a colour.
/// Opened, the design is shown as saved, and the rebuild says both came out differently. The
/// folded sheet changes through STEP, so Joint keeps its own native records, as does Grown.
/// Undo shows both rebuilt. The offset and the colour are still on the blend's face.
#[test]
fn a_blend_folded_at_an_imported_rims_seam_saved_by_0_69_0_says_it_came_out_differently() {
    let (joint, grown) = (2.0 * PI * 8.0 * 10.0, 2.0 * PI * 8.02 * 10.0);
    let red = [0xcc, 0x33, 0x00];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/blend-surface-seam-in-a-rims-gap-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let areas = |s: &mut Session, when: &str, want: [f64; 2]| {
        let got = [area_of(s, "Joint"), area_of(s, "Grown")];
        assert!((got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3, "{when}: {got:?} against {want:?}");
        assert_eq!(painted(s, "Joint"), vec![red], "{when}: the colour is on the blend's face");
    };
    let (joint_saved, grown_saved) = (680.1126, 680.8498);
    areas(&mut opened, "shown as 0.69.0 saved them", [joint_saved, grown_saved]);
    let said = opened.settle_recheck(true);
    let about =
        |body: &str| said.iter().find(|line| line.starts_with(&format!("{body} came out differently"))).unwrap_or_else(|| panic!("{body}: {said:?}"));
    assert!(about("Joint").contains("Undo shows the rebuilt one"), "{said:?}");
    assert!(about("Grown").contains("Undo shows the rebuilt one"), "{said:?}");
    assert_eq!(said.len(), 2, "nothing about the imported tube or the cylinder: {said:?}");
    areas(&mut opened, "both kept as saved", [joint_saved, grown_saved]);
    run(&mut opened, "edit.undo", json!({}));
    // (the blend's surface runs through 41 stations: its area is right to 1e-6 of itself)
    areas(&mut opened, "both rebuilt", [joint, grown]);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// #38505, review: rims of several edges keep the start they had. A 16 x 12.8 block 10 high (Low) and
/// an 8 x 6.4 one 30 above it (High), both centered on the z axis, joined by a stitched G3 blend
/// between Low's top outline and High's bottom one: one solid, as before the round rims' fix. A start
/// moved to a corner by a rounding error had the blend refused.
///
/// No section of a blend of like outlines leaves the range between them, so its volume lies between
/// `30 · 8 · 6.4` = 1536 and `30 · 16 · 12.8` = 6144, over the blocks' own 2048 and 512.
#[test]
fn a_blend_between_two_blocks_outlines_keeps_building() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-8, -6.4, 0], "length": 16, "width": 12.8, "height": 10, "body_name": "Low"}));
    run(&mut s, "solid.box", json!({"corner": [-4, -3.2, 40], "length": 8, "width": 6.4, "height": 10, "operation": "new", "body_name": "High"}));
    let rim = |x: f64, y: f64, z: f64| json!([[0, -y, z], [x, 0, z], [0, y, z], [-x, 0, z]]);
    run(
        &mut s,
        "surface.blend",
        json!({
            "from": {"body": "Low", "edges": rim(8.0, 6.4, 10.0)},
            "to": {"body": "High", "edges": rim(4.0, 3.2, 40.0)},
            "continuity": ["g3", "g3"],
            "stitch": true
        }),
    );
    assert_eq!(s.model.state().bodies.len(), 1, "one solid");
    let got = volume(&mut s) - 2048.0 - 512.0;
    assert!((1536.0..6144.0).contains(&got), "the blend holds {got}");
}

/// A block `length` x `width` and 10 high round the z axis from `z` up, its upright edges rounded by
/// `r`, with a point on each edge of its rim at `rim`.
fn rounded_block(s: &mut Session, name: &str, [length, width, r]: [f64; 3], z: f64, rim: f64) -> Value {
    let (x, y) = (length / 2.0, width / 2.0);
    let corners = [(x, y), (x, -y), (-x, y), (-x, -y)];
    run(s, "solid.box", json!({"corner": [-x, -y, z], "length": length, "width": width, "height": 10, "operation": "new", "body_name": name}));
    run(s, "solid.fillet", json!({"edges": corners.map(|(x, y)| [x, y, z + 5.0]), "radius": r}));
    let mid = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let mut picks = vec![[0.0, -y, rim], [x, 0.0, rim], [0.0, y, rim], [-x, 0.0, rim]];
    picks.extend(corners.map(|(x, y)| [x - mid * x.signum(), y - mid * y.signum(), rim]));
    json!({"body": name, "edges": picks})
}

/// A prism 10 high from `z` up over the outline the sketch commands in `outline` draw.
fn prism_over(s: &mut Session, name: &str, z: f64, outline: &[(&str, Value)]) {
    let sketch = format!("{name} outline");
    let plane = json!({"origin": [0, 0, z], "normal": [0, 0, 1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    run(s, "sketch.create", json!({"plane": plane, "name": sketch}));
    for (command, params) in outline {
        run(s, command, params.clone());
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": sketch, "distance": 10, "operation": "new", "body_name": name}));
}

/// The one body a Blend Surface stitched from `from` to `to` leaves, and whether it is closed.
fn stitched_blend(s: &mut Session, from: Value, to: Value, continuity: [&str; 2]) -> bool {
    run(s, "surface.blend", json!({"from": from, "to": to, "continuity": continuity, "stitch": true, "body_name": "Joined"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Joined"], "one body");
    bodies[0].is_closed()
}

/// Between two blocks with rounded corners, 16.44 apart: one closed solid of 19587.738 mm³, within
/// 0.01. That is the volume worked out outside the kernel, both blocks included, with the blend as
/// a closed cubic through ever more stations: 19587.7275 at 161, 19587.7373 at 321, 19587.7381 at
/// 641. The same through 41 stations holds 19587.2349, as 0.70.0 made it (19587.235).
#[test]
fn a_blend_between_two_rounded_blocks_makes_one_closed_solid() {
    let mut s = Session::default();
    let from = rounded_block(&mut s, "Low", [33.12, 13.232, 3.765], 0.0, 10.0);
    let to = rounded_block(&mut s, "High", [39.85, 17.382, 4.98], 26.44, 26.44);
    assert!(stitched_blend(&mut s, from, to, ["g2", "g0"]), "one closed solid");
    let got = volume(&mut s);
    assert!((got - 19587.738).abs() < 0.01, "the solid holds {got}");
}

/// Between slots 80 x 2 and 80 x 3, 5 apart, no fit lies on the rims: the body stays open, as in
/// 0.70.0, and is not refused. It holds the two slots, `10 (78 · 2 + pi)` and
/// `10 (77 · 3 + 2.25 pi)` mm³.
#[test]
fn a_blend_between_two_long_slots_that_cannot_close_is_left_open_not_refused() {
    let mut s = Session::default();
    for (name, width, z) in [("Low", 2.0, 0.0), ("High", 3.0, 15.0)] {
        let end = 40.0 - width / 2.0;
        prism_over(&mut s, name, z, &[("sketch.slot.center_to_center", json!({"p0": [-end, 0], "p1": [end, 0], "width": width}))]);
    }
    let rim = |name: &str, width: f64, z: f64| json!({"body": name, "edges": [[0, -width / 2.0, z], [40, 0, z], [0, width / 2.0, z], [-40, 0, z]]});
    assert!(!stitched_blend(&mut s, rim("Low", 2.0, 10.0), rim("High", 3.0, 15.0), ["g0", "g0"]), "an open body");
    let got = volumes_of(&s, "Joined")[0];
    assert!((got - 10.0 * (387.0 + 3.25 * PI)).abs() < 0.01, "the slots hold {got}");
}

/// From a block's straight edge to one that jogs by 8 at x 40, its corners rounded by 0.2 of the jog,
/// 16 away and 5 up: 0.70.0 sews the blend to both blocks.
#[test]
fn a_blend_from_a_straight_edge_to_a_jogged_one_is_sewn_to_both() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 100, "width": 30, "height": 10, "body_name": "Low"}));
    let (near, far) = (1.6 * (1.0 - std::f64::consts::FRAC_1_SQRT_2), 1.6 * std::f64::consts::FRAC_1_SQRT_2);
    let line = |points: Value| ("sketch.line", json!({"points": points}));
    let arc = |start: Value, through: Value, end: Value| ("sketch.arc.three_point", json!({"start": start, "through": through, "end": end}));
    prism_over(
        &mut s,
        "High",
        5.0,
        &[
            line(json!([[0, 16], [38.4, 16]])),
            arc(json!([38.4, 16]), json!([38.4 + far, 16.0 + near]), json!([40, 17.6])),
            line(json!([[40, 17.6], [40, 22.4]])),
            arc(json!([40, 22.4]), json!([40.0 + near, 22.4 + far]), json!([41.6, 24])),
            line(json!([[41.6, 24], [100, 24], [100, 56], [0, 56], [0, 16]])),
        ],
    );
    let to =
        json!({"body": "High", "edges": [[20, 16, 15], [38.4 + far, 16.0 + near, 15], [40, 20, 15], [40.0 + near, 22.4 + far, 15], [70, 24, 15]]});
    assert!(!stitched_blend(&mut s, json!({"body": "Low", "edges": [[50, 0, 10]]}), to, ["g1", "g1"]), "its sides stay open");
}

/// #38505: `coaxial-rims-blend-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --allow-errors --save`), holds two upright cylinders on the z axis, Low of radius 4 from z = 0 and
/// High of radius 18 and height 10 from z = 15, and a stitched G0 Blend Surface (Joint) from Low's top
/// rim to High's bottom one. Low's height, `Tall`, was 9.9, which built, and then 10, which leaves 5
/// between the rims: 0.69.0 refused the blend there and saved the two cylinders apart.
///
/// The blend is the cone between the rims, so the one solid is `pi 16 10 + pi 324 10 +
/// pi 5 / 3 (16 + 72 + 324)` = 12838.6 mm³, within 0.06 as the blend's rims are cubics through 40
/// steps round each circle (derived at the kernel's tests of the same blend).
///
/// The design opens as saved, then as the one solid: the note names the blend and says Low and High are
/// no longer bodies of their own, and Undo shows both as saved.
#[test]
fn a_blend_between_coaxial_rims_refused_by_0_69_0_builds_when_opened() {
    let (low, high) = (160.0 * PI, 3240.0 * PI);
    let joined = low + high + PI * 5.0 / 3.0 * (16.0 + 72.0 + 324.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/coaxial-rims-blend-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let cylinders = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        for (name, want) in [("Low", low), ("High", high)] {
            let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{when}: no {name}: {m}"));
            let got = body["volume_mm3"].as_f64().unwrap();
            assert!(rel(got, want) < 1e-9, "{when}: {name} is {got} against {want}");
        }
    };
    cylinders(&mut opened, "shown as 0.69.0 saved them");
    assert_eq!(opened.model.state().bodies.len(), 2, "0.69.0 saved the two cylinders");
    assert!(opened.model.results.iter().any(|r| r.name == "Joint" && r.error.is_some()), "0.69.0 refused the blend");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Joint failed when this design was saved") && !said.contains("came out differently"), "{said}");
    assert!(said.contains("Low is no longer a body of its own") && said.contains("High is no longer a body of its own"), "{said}");
    assert!(said.contains("Undo shows them as they were saved"), "{said}");
    run(&mut opened, "edit.undo", json!({}));
    cylinders(&mut opened, "kept as saved");
    run(&mut opened, "edit.redo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert_eq!(opened.model.state().bodies.len(), 1, "one solid");
    let got = volume(&mut opened);
    assert!((got - joined).abs() < 0.06, "rebuilt: {got} against {joined}");
}
