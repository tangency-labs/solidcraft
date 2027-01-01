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

/// #39292: the same two blocks, their outlines picked from any of the four edges first on both. From
/// the right one (the issue's script) the feature's check refused the sewn body. Every order gives
/// one solid of the same volume, 6189.6 ± 0.2 (worked out at the kernel's test of the same blend),
/// with "Certify geometry" off, as in a new design.
#[test]
fn a_blend_between_two_blocks_outlines_builds_from_any_first_edge() {
    solidcraft_kernel::rigor::following_designs(|| {
        for first in 0..4 {
            let mut s = Session::default();
            assert!(!s.doc.certify_geometry);
            run(&mut s, "solid.box", json!({"corner": [-8, -6.4, 0], "length": 16, "width": 12.8, "height": 10, "body_name": "Low"}));
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-4, -3.2, 40], "length": 8, "width": 6.4, "height": 10, "operation": "new", "body_name": "High"}),
            );
            let rim = |x: f64, y: f64, z: f64| {
                let mut picks = [[x, 0.0, z], [0.0, y, z], [-x, 0.0, z], [0.0, -y, z]];
                picks.rotate_left(first);
                json!(picks)
            };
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
            assert_eq!(s.model.state().bodies.len(), 1, "from edge {first}: one solid");
            let got = volume(&mut s);
            assert!((got - 6189.6).abs() < 0.2, "from edge {first}: {got}");
        }
    });
}

/// #39292: a later step on that blend, and the design saved and opened again. 0.74.0 and 0.75.0 let
/// the blend itself through from every edge, but from the right one its body still failed the full
/// check, so a cut through it was refused.
///
/// The cut takes the slab from z = 20 to 25 out of the blend, which runs from 10 to 40. By the sections
/// worked out at the kernel's test of the same blend, that holds 659.05 to 659.21 mm³ of the 6189.41 to
/// 6189.73, for section chords from 30.17 to 30.43: 5530.36 to 5530.52 are left, in two pieces.
#[test]
fn a_blend_between_two_blocks_outlines_is_cut_and_opened_again_from_any_first_edge() {
    let dir = std::env::temp_dir().join(format!("sc-outlines-blend-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for first in 0..4 {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-8, -6.4, 0], "length": 16, "width": 12.8, "height": 10, "body_name": "Low"}));
        run(&mut s, "solid.box", json!({"corner": [-4, -3.2, 40], "length": 8, "width": 6.4, "height": 10, "operation": "new", "body_name": "High"}));
        let rim = |x: f64, y: f64, z: f64| {
            let mut picks = [[x, 0.0, z], [0.0, y, z], [-x, 0.0, z], [0.0, -y, z]];
            picks.rotate_left(first);
            json!(picks)
        };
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
        let holds = |s: &mut Session, step: &str, bodies: usize, want: f64, within: f64| {
            let path = dir.join(format!("{step}-{first}.sc"));
            run(s, "file.save", json!({"path": path}));
            let mut opened = Session::default();
            run(&mut opened, "doc.open", json!({"path": path}));
            for (s, when) in [(s, "made"), (&mut opened, "opened again")] {
                let state = s.model.state();
                assert_eq!(state.bodies.len(), bodies, "{step} from edge {first}, {when}");
                for b in &state.bodies {
                    solidcraft_kernel::detach_kept(&b.body).run().unwrap_or_else(|e| panic!("{step} from edge {first}, {when}: {e}"));
                }
                let got = volume(s);
                assert!((got - want).abs() < within, "{step} from edge {first}, {when}: {got}");
            }
        };
        holds(&mut s, "blend", 1, 6189.6, 0.2);
        run(&mut s, "solid.box", json!({"corner": [-20, -20, 20], "length": 40, "width": 40, "height": 5, "operation": "cut"}));
        holds(&mut s, "cut", 2, 5530.44, 0.1);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// #39292: `two-outlines-blend-0.72.0.sc`, saved by SolidCraft 0.72.0 (`solidcraft-cli run
/// --validation off --save`), holds the blend above picked from the right edge first on both blocks.
/// With its check on, 0.72.0 refused that body: its edges are up to 0.353 wide, over 1000 times the
/// tolerance it was saved with. Opened under the same mode it is shown as saved, and the rebuild is
/// the same shape with the tolerance its edges need (the make family's pending result version,
/// `make-stitch-tolerance-over-its-trims.txt`), so nothing is said and the full check passes.
#[test]
fn a_blend_between_two_blocks_outlines_saved_by_0_72_0_rebuilds_with_the_tolerance_its_edges_need() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/two-outlines-blend-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    opened.set_validation(solidcraft_kernel::Validation::Off);
    run(&mut opened, "doc.open", json!({"path": path}));
    let checked = |s: &Session| {
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "one solid");
        solidcraft_kernel::detach_kept(&state.bodies[0].body).run()
    };
    let got = volume(&mut opened);
    assert!((got - 6189.6).abs() < 0.2, "as saved: {got}");
    assert!(checked(&opened).is_err(), "the body as 0.72.0 saved it fails the check");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    let got = volume(&mut opened);
    assert!((got - 6189.6).abs() < 0.2, "rebuilt: {got}");
    checked(&opened).unwrap_or_else(|e| panic!("rebuilt: {e}"));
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
