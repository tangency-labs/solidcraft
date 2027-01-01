//! A round on the short edge of a thickened loft (#37091), where the round's surface was refused at
//! most radii; and Thicken of picked faces of a solid (#15322).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// The surface loft of #37091 through three splines on parallel planes, thickened 2.4 mm.
fn thickened() -> Session {
    let mut s = crate::session();
    let sections = [
        (-60, json!([[-50.92, 0], [-28.01, 11.01], [3.88, 15.28], [28.01, 10.38], [50.92, 0.24]])),
        (-10, json!([[-56.7, 0], [-31.19, 16.45], [-3.47, 22.26], [31.19, 13.98], [56.7, -1.25]])),
        (30, json!([[-44.7, 0], [-24.59, 18.79], [3.27, 24.68], [24.59, 20.8], [44.7, 0.12]])),
    ];
    for (y, points) in sections {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, y, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections: Vec<Value> = (1..=3).map(|i| json!({"sketch": format!("Sketch{i}"), "curves": ["s1"]})).collect();
    run(&mut s, "surface.loft", json!({"sections": sections}));
    run(&mut s, "surface.thicken", json!({"bodies": ["Body1"], "thickness": 2.4, "symmetric": false}));
    s
}

/// The volume and the number of faces of the thickened loft, valid.
fn measured(s: &mut Session) -> (f64, u64) {
    let state = s.world_state().unwrap();
    let check = solidcraft_kernel::validity(&state.body("Body2").unwrap().body);
    assert!(check.ok(), "{check:?}");
    let m = run(s, "inspect.measure", json!({"bodies": ["Body2"]}))["bodies"][0].clone();
    (m["volume_mm3"].as_f64().unwrap(), m["faces"].as_u64().unwrap())
}

/// Its short edge takes a round at each of `radii`. A round of radius `r` along an edge takes off a
/// volume that grows as `r^2`; each of these does to 2 parts in 100 of the 0.1 mm one's, which was
/// never refused (the edge's two faces are slightly curved).
fn rounded_at(radii: &[f64], follow_designs: bool) {
    let mut base = if follow_designs { solidcraft_kernel::rigor::following_designs(thickened) } else { thickened() };
    let (sharp, faces) = measured(&mut base);
    let mut all_radii = Vec::with_capacity(radii.len() + 1);
    all_radii.push(0.1_f64);
    all_radii.extend_from_slice(radii);
    let results: Vec<std::sync::Mutex<Option<f64>>> = (0..all_radii.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(all_radii.len()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        let work = || {
                            loop {
                                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(&r) = all_radii.get(idx) else { break };
                                let mut s = base.scratch();
                                run(&mut s, "solid.fillet", json!({"edges": [{"body": "Body2", "index": 0}], "radius": r}));
                                let (volume, now) = measured(&mut s);
                                assert_eq!(now, faces + 1, "{r} mm: the round is one face more");
                                *results[idx].lock().unwrap() = Some((sharp - volume) / (r * r));
                            }
                        };
                        if follow_designs {
                            solidcraft_kernel::rigor::following_designs(work);
                        } else {
                            work();
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
    let shares: Vec<f64> = results.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect();
    let least = shares[0];
    assert!(least > 0.1, "a round takes something off: {least}");
    for (&r, &got) in radii.iter().zip(&shares[1..]) {
        assert!((got - least).abs() < 0.02 * least, "{r} mm: {got} against {least}");
    }
}

/// As the app builds a design, with "Certify geometry" off.
#[test]
fn the_short_edge_of_a_thickened_loft_is_rounded() {
    rounded_at(&[0.3, 0.4, 0.54, 0.6, 0.9, 1.0, 1.5, 2.0], true);
}

/// With "Certify geometry" on.
#[test]
fn the_short_edge_of_a_thickened_loft_is_rounded_with_certified_geometry() {
    rounded_at(&[0.3, 0.54, 0.7, 0.9, 1.1, 1.5, 2.0], false);
}

fn volume(s: &Session, body: &str) -> f64 {
    s.world_state().unwrap().body(body).unwrap_or_else(|| panic!("no {body}")).measure().unwrap().volume
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-6 * want.abs().max(1.0), "{got} instead of {want}");
}

fn reopened(s: &Session) -> Session {
    Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// A block of 40 x 20 x 10 mm from the origin.
fn block() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Block"}));
    s
}

/// The block's top, thickened with every operation: a plate of its own, one that stands on the
/// block, a cut of 2 mm and what a wall of 2 mm shares with the block. One Undo takes it back, and
/// the copied face is out of sight.
#[test]
fn a_picked_face_of_a_solid_is_thickened_with_every_operation() {
    for (operation, thickness, body, want) in
        [("new_body", 2.0, "Plate", 1600.0), ("join", 2.0, "Block", 9600.0), ("cut", -2.0, "Block", 6400.0), ("intersect", -2.0, "Block", 1600.0)]
    {
        let mut s = block();
        let before = s.doc.to_json();
        let mut params = json!({"faces": [[20, 10, 10]], "thickness": thickness, "operation": operation});
        if operation == "new_body" {
            params["body_name"] = json!("Plate");
        } else {
            params["targets"] = json!(["Block"]);
        }
        run(&mut s, "surface.thicken", params);
        near(volume(&s, body), want);
        near(volume(&reopened(&s), body), want);
        let sheets: Vec<_> = s.model.state().bodies.iter().filter(|b| b.body.is_surface()).map(|b| b.name.clone()).collect();
        assert!(sheets.len() == 1 && !s.body_visible(&sheets[0]) && s.body_visible(body), "{operation}: {sheets:?}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{operation}: one Undo");
    }
}

/// The wall follows the face it was made from. A round post of 10 mm radius gets a sleeve 3 mm
/// thick, which is as thick round a post of 12 mm, and on the saved design.
#[test]
fn a_thickened_face_follows_its_solid() {
    let ring = |r: f64| std::f64::consts::PI * ((r + 3.0).det_powi(2) - r * r) * 20.0;
    let mut s = crate::session();
    let post = json!({"base": [5, 5, 0], "radius": 10, "height": 20, "body_name": "Post"});
    run(&mut s, "solid.cylinder", post.clone());
    run(&mut s, "surface.thicken", json!({"faces": [{"face": [15, 5, 7], "body": "Post"}], "thickness": 3, "body_name": "Sleeve"}));
    near(volume(&s, "Sleeve"), ring(10.0));
    let cylinder = s.doc.features[0].id;
    let mut wider = post;
    wider["radius"] = json!(12);
    run(&mut s, "timeline.redefine", json!({"feature": cylinder, "command": "solid.cylinder", "params": wider}));
    near(volume(&s, "Sleeve"), ring(12.0));
    near(volume(&reopened(&s), "Sleeve"), ring(12.0));
}

/// Faces of one solid that meet make one wall, also round a sharp corner; faces of two solids make
/// a wall on each.
#[test]
fn several_picked_faces_are_thickened_together() {
    let mut s = block();
    run(&mut s, "surface.thicken", json!({"faces": [[20, 10, 10], [40, 10, 5]], "thickness": 2, "body_name": "Cap"}));
    // 40 x 20 and 10 x 20 mm, 2 mm thick, and the corner between them, 2 x 2 x 20 mm.
    near(volume(&s, "Cap"), 1600.0 + 400.0 + 80.0);

    let mut s = block();
    run(&mut s, "solid.box", json!({"corner": [60, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other", "operation": "new_body"}));
    let made = run(&mut s, "surface.thicken", json!({"faces": [[20, 10, 10], [65, 5, 10]], "thickness": 1}));
    let mut volumes: Vec<f64> = made["created_bodies"].as_array().unwrap().iter().map(|b| volume(&s, b.as_str().unwrap())).collect();
    volumes.sort_by(f64::total_cmp);
    assert_eq!(volumes.len(), 2, "{made}");
    near(volumes[0], 100.0);
    near(volumes[1], 800.0);
}

/// A face is thickened where it is shown: of a part moved 100 mm along x, from the root, from the
/// part and from another moved part.
#[test]
fn a_face_of_a_moved_part_is_thickened_where_it_is_shown() {
    for active in ["root", "Part", "Beside"] {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Block"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "Beside", "grounded": false}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [100, 0, 0]}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Beside:1", "space": "world", "translate": [0, 50, 0]}));
        run(&mut s, "component.activate", json!({"component": active}));
        let made = run(&mut s, "surface.thicken", json!({"faces": [[120, 10, 10]], "thickness": 2}));
        let plate = made["created_bodies"][0].as_str().unwrap();
        for s in [&s, &reopened(&s)] {
            near(volume(s, plate), 1600.0);
            let state = s.world_state().unwrap();
            let b = state.body(plate).unwrap().body.exact_bounds().unwrap();
            let got = [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z];
            let want = [100.0, 0.0, 10.0, 140.0, 20.0, 12.0];
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{active}: {got:?}");
        }
    }
}

/// Edit Feature takes a face too: the wall moves from one face to another, the new sheet goes
/// before it in the timeline, out of sight, and one Undo takes the edit back.
#[test]
fn an_edited_thicken_takes_another_face() {
    let mut s = block();
    run(&mut s, "surface.thicken", json!({"faces": [[20, 10, 10]], "thickness": 2, "body_name": "Plate"}));
    let before = s.doc.to_json();
    let feature = s.doc.features.last().unwrap().id;
    let params = json!({"faces": [[40, 10, 5]], "thickness": 3, "body_name": "Plate"});
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "surface.thicken", "params": params}));
    near(volume(&s, "Plate"), 600.0);
    near(volume(&reopened(&s), "Plate"), 600.0);
    assert_eq!(s.doc.features.last().unwrap().id, feature, "the sheet comes first");
    let state = s.model.state();
    assert!(state.bodies.iter().filter(|b| b.body.is_surface()).all(|b| !s.body_visible(&b.name)));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// A face added in Edit Feature goes into the sheet the Thicken has of the same solid, so the corner
/// between the two is filled: 40 x 20 and 20 x 10, 2 thick, and 20 x 2 x 2 between them. A sheet
/// that another feature takes too stays as it is.
#[test]
fn a_face_added_to_a_thicken_meets_the_first_one() {
    let mut s = block();
    run(&mut s, "surface.thicken", json!({"faces": [[20, 10, 10]], "thickness": 2, "body_name": "Plate"}));
    let feature = s.doc.features.last().unwrap().id;
    let sheets = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().filter(|b| b.body.is_surface()).map(|b| b.name.clone()).collect() };
    let sheet = sheets(&s);
    let (before, count) = (s.doc.to_json(), s.doc.features.len());
    let edit = |bodies: &[String], face: [f64; 3]| {
        let face = json!({"face": face, "body": "Block"});
        let params = json!({"bodies": bodies, "faces": [face], "thickness": 2, "body_name": "Plate"});
        json!({"feature": feature, "command": "surface.thicken", "params": params})
    };
    run(&mut s, "timeline.redefine", edit(&sheet, [40.0, 10.0, 5.0]));
    near(volume(&s, "Plate"), 2080.0);
    near(volume(&reopened(&s), "Plate"), 2080.0);
    assert_eq!((s.doc.features.len(), sheets(&s)), (count, sheet.clone()), "no second sheet");
    assert!(!s.body_visible(&sheet[0]));
    // The same face again changes nothing.
    run(&mut s, "timeline.redefine", edit(&sheet, [40.0, 5.0, 5.0]));
    near(volume(&s, "Plate"), 2080.0);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);

    // With the history rolled back to before the Thicken, as the window edits it.
    let at = s.doc.feature_index(feature).unwrap();
    run(&mut s, "timeline.rollback", json!({"position": at}));
    run(&mut s, "timeline.redefine", edit(&sheet, [40.0, 10.0, 5.0]));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    near(volume(&s, "Plate"), 2080.0);
    run(&mut s, "timeline.rollback", json!({"position": at}));
    let params = json!({"faces": [[0, 10, 5]], "thickness": 2, "body_name": "Plate"});
    run(&mut s, "timeline.redefine", json!({"feature": feature, "command": "surface.thicken", "params": params}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    near(volume(&s, "Plate"), 400.0);
    assert!(sheets(&s).len() == 2 && sheets(&s).iter().all(|b| !s.body_visible(b)), "a sheet made behind the marker is hidden too");

    let mut s = block();
    run(&mut s, "surface.thicken", json!({"faces": [[20, 10, 10]], "thickness": 2, "body_name": "Plate"}));
    run(&mut s, "surface.thicken", json!({"bodies": sheet, "thickness": 1, "body_name": "Thin"}));
    run(&mut s, "timeline.redefine", edit(&sheet, [40.0, 10.0, 5.0]));
    near(volume(&s, "Thin"), 800.0);
    assert_eq!(sheets(&s).len(), 2, "the shared sheet stays as it is");
}

/// What can't be thickened is refused with the reason, and leaves the design as it was.
#[test]
fn a_picked_face_that_cannot_be_thickened_is_refused() {
    let mut s = block();
    // A second block that stands on the first: the two share the place [5, 5, 10].
    run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 10, "width": 10, "height": 10, "body_name": "Upper", "operation": "new_body"}));
    let before = s.doc.to_json();
    for (faces, why) in [
        (json!([[20, 10, 30]]), "no face at [20, 10, 30]"),
        (json!([{"face": [20, 10, 10], "body": "Nope"}]), "no face of `Nope`"),
        (json!([[5, 5, 10]]), "several bodies"),
        (json!([]), "`faces` must list"),
        (json!([[1, 2]]), "`faces` must list"),
        (json!([{"face": [20, 10, 10], "side": 1}]), "`faces` must list"),
        (json!("top"), "`faces` must list"),
    ] {
        let said = s.execute("surface.thicken", &json!({"faces": faces, "thickness": 1})).unwrap_err().to_string();
        assert!(said.contains(why), "{faces}: {said}");
        assert_eq!(s.doc.to_json(), before, "{faces}");
    }
    // A thickness of nothing is refused after the sheet was made: that one goes too.
    s.execute("surface.thicken", &json!({"faces": [[20, 10, 10]], "thickness": 0})).unwrap_err();
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "surface.thicken", json!({"faces": [{"face": [5, 5, 10], "body": "Upper"}], "thickness": -1, "body_name": "Under"}));
    near(volume(&s, "Under"), 100.0);
}
