use super::*;

/// The opened cup of `patch-crown-cup-0.70.0.sc`: a cylinder of radius 25 hollowed by one of
/// radius 60 lying across it, and a Patch with crown 0.12 on the curved rim.
fn cup_cover(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 25, "height": 40, "base": [0, 0, -10], "axis": "Z", "body_name": "Cup"}));
    run(s, "solid.cylinder", json!({"radius": 60, "height": 200, "base": [0, -100, 70], "axis": "Y", "operation": "cut", "targets": ["Cup"]}));
    let high = 70.0 - (60.0f64 * 60.0 - 25.0 * 25.0).sqrt();
    let rim = json!([[25, 0, high], [0, 25, 10], [-25, 0, high], [0, -25, 10]]);
    run(s, "surface.patch", json!({"edges": rim, "body": "Cup", "body_name": "Cover", "crown": 0.12}));
}

/// The trimmed curved floor of `patch-crown-floor.json` (the steps of #37173 up to its patch).
fn floor(s: &mut Session) {
    let steps: Vec<Value> = serde_json::from_str(include_str!("fixtures/patch-crown-floor.json")).unwrap();
    for step in steps {
        run(s, step["command"].as_str().unwrap(), step["params"].clone());
    }
}

/// The patch of #37173 on the floor's four-sided opening, tangent to the floor.
fn floor_patch(s: &mut Session, crown: f64) {
    let edges = json!([[-50.8, 0.092105, 50.355438], [0.252797, 38.1, 48.52923], [50.8, -0.091643, 57.216941], [0.077576, -38.1, 48.503418]]);
    run(s, "surface.patch", json!({"body": "Floor", "edges": edges, "continuity": "g1", "crown": crown, "body_name": "Fill"}));
}

fn area(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().area
}

/// #37458: SolidCraft 0.70.0 saved both designs when a patch's crown was a bump cut off along the
/// patch's grid. This build makes it one smooth rise (the pending result version
/// `make-patch-crown-smooth.txt`), with less area for the same height, so the saved patch is not
/// this build's result: opened, it is shown as saved, the rebuild says it came out differently
/// and keeps it, and Undo shows it rebuilt, as the design built fresh here.
#[test]
fn crowned_patches_saved_by_0_70_0_say_they_came_out_differently() {
    let mut cup = Session::default();
    cup_cover(&mut cup);
    let mut fill = Session::default();
    floor(&mut fill);
    floor_patch(&mut fill, 0.05);
    for (file, name, now) in [("cup", "Cover", area(&cup, "Cover")), ("floor", "Fill", area(&fill, "Fill"))] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/patch-crown-{file}-0.70.0.sc"));
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        let saved = area(&opened, name);
        assert!(saved - now > 10.0, "{file}: a smooth rise has less area than the lumpy one: {now} vs {saved}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{file}: {said}");
        assert!((area(&opened, name) - saved).abs() < 1e-6, "{file}: kept as saved");
        run(&mut opened, "edit.undo", json!({}));
        assert!((area(&opened, name) - now).abs() < 1e-6, "{file}: rebuilt as built here: {} vs {now}", area(&opened, name));
    }
}

/// #37173: a tangent patch with a larger crown was built, and then Stitch refused it for a break
/// in its tangent, where the bump was cut off. It now stitches into the floor it fills.
#[test]
fn a_crowned_tangent_patch_stitches_into_its_floor() {
    for crown in [0.05, 0.1, 0.2] {
        let mut s = Session::default();
        floor(&mut s);
        floor_patch(&mut s, crown);
        let apart = area(&s, "Floor") + area(&s, "Fill");
        run(&mut s, "surface.stitch", json!({"bodies": ["Floor", "Fill"], "body_name": "Whole"}));
        let st = s.world_state().unwrap();
        assert_eq!(st.bodies.len(), 1, "crown {crown}: one sheet");
        let whole = solidcraft_kernel::measure(&st.bodies.first().unwrap().body).unwrap().area;
        assert!((whole - apart).abs() < 1e-3, "crown {crown}: {whole} against {apart}");
    }
}

/// A wall that fits a crowned patch is built on both its sides. Thicken offsets the whole surface
/// under the face; past the loop the fitted heights rippled more tightly than on the patch, so the
/// offset of this five-sided opening's patch folded for a wall of 0.264.
///
/// The two walls are `A t + t^2 M + t^3 G / 3` and `A t - t^2 M + t^3 G / 3` for the patch's area
/// `A`, integrated mean curvature `M` and integrated Gaussian curvature `G`. A height field's
/// normals stay on one half of the sphere, and here none is met more than twice, so `G` is under
/// `4 pi` and the walls add up to `2 A t` within `2 t^3 / 3` times that.
#[test]
fn a_crowned_patch_over_five_curved_edges_thickens_on_both_sides() {
    let corners = [[5.783, -0.259], [2.432, 6.086], [-4.414, 3.126], [-4.618, -3.847], [2.105, -6.303]];
    let (radius, high) = (12.216f64, 25.434);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let mut rim = Vec::new();
    for (k, a) in corners.iter().enumerate() {
        let b = corners[(k + 1) % corners.len()];
        run(&mut s, "sketch.line", json!({"points": [a, b]}));
        let [x, y] = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        rim.push([x, y, high - (radius * radius - x * x).sqrt()]);
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 32, "body_name": "Cup"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": radius, "height": 40, "base": [0, -20, high], "axis": "Y", "operation": "cut", "targets": ["Cup"]}),
    );
    run(&mut s, "surface.patch", json!({"edges": rim, "body": "Cup", "body_name": "Cover", "crown": 0.05}));
    let area = area(&s, "Cover");
    let cup = volume(&mut s);
    let t = 0.264;
    let mut both = 0.0;
    for wall in [t, -t] {
        run(&mut s, "surface.thicken", json!({"bodies": ["Cover"], "thickness": wall}));
        both += volume(&mut s) - cup;
        run(&mut s, "edit.undo", json!({}));
    }
    let slack = 2.0 * t * t * t / 3.0 * 4.0 * std::f64::consts::PI;
    assert!((both - 2.0 * area * t).abs() < slack, "{both} against {}", 2.0 * area * t);
}

/// A curvature-continuous patch with crown 0.05 on a six-sided opening in a cylinder of radius
/// 60 (`patch-crown-six-sides.json`): six pieces about a centre. The crown climbed along the
/// curves where they meet but was only level across them, which made a crease of some degrees
/// there, and Thicken refused the face (#37458).
///
/// The walls on its two sides add up to `2 A t` within `2 t^3 / 3` times the integrated Gaussian
/// curvature, under `4 pi` as above.
#[test]
fn a_crowned_patch_on_six_sides_thickens_on_both_sides() {
    let mut s = Session::default();
    let steps: Vec<Value> = serde_json::from_str(include_str!("fixtures/patch-crown-six-sides.json")).unwrap();
    for step in steps {
        run(&mut s, step["command"].as_str().unwrap(), step["params"].clone());
    }
    let area = area(&s, "Cover");
    let t = 0.4;
    let mut both = 0.0;
    for wall in [t, -t] {
        run(&mut s, "surface.thicken", json!({"bodies": ["Cover"], "thickness": wall, "operation": "new", "body_name": "Wall"}));
        both += solidcraft_kernel::measure(&s.world_state().unwrap().body("Wall").unwrap().body).unwrap().volume;
        run(&mut s, "edit.undo", json!({}));
    }
    let slack = 2.0 * t * t * t / 3.0 * 4.0 * std::f64::consts::PI;
    assert!((both - 2.0 * area * t).abs() < slack, "{both} against {}", 2.0 * area * t);
}

/// The same design saved by 0.70.0, whose crown was the old bump, with the 0.4 mm wall on it
/// (73.181804 mm^3): it opens as saved and says that it came out differently. Undo shows this
/// build's wall, on the patch it makes now.
#[test]
fn a_wall_on_a_crowned_six_sided_patch_saved_by_0_70_0_opens_as_saved() {
    let wall = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Wall").unwrap().body).unwrap().volume;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-crown-six-sides-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((wall(&s) - 73.181804).abs() < 1e-5, "0.70.0's own wall: {}", wall(&s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((wall(&s) - 73.181804).abs() < 1e-5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    // The wall is its patch's area times 0.4 but for the patch's bend, under 2 % here.
    let flat = 0.4 * area(&s, "Cover");
    assert!((wall(&s) - flat).abs() < 0.02 * flat, "rebuilt: {} on {flat}", wall(&s));
}

/// `patch-crown-slot-wall-0.70.0.sc`: a slot of 40 x 8 cut across by a cylinder of radius 60, its
/// curved rim patched with crown 0.1 and thickened by 0.6 mm, saved by 0.70.0. The smooth rise
/// bends tighter beside the long edges than that wall is thick, so this build refuses it: the
/// design opens as saved, the wall with it, and says why and what fits. Undo shows the rebuilt
/// design, which has the patch as built fresh here and no wall. The new patch takes a wall of 0.4 mm.
#[test]
fn a_wall_too_thick_for_the_smooth_crown_saved_by_0_70_0_opens_as_saved_and_says_why() {
    let wall = |s: &Session| Some(solidcraft_kernel::measure(&s.world_state().unwrap().body("Wall")?.body).unwrap().volume);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patch-crown-slot-wall-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (saved, cover) = (wall(&s).unwrap(), area(&s, "Cover"));
    assert!((saved - 0.6 * cover).abs() < 0.05 * saved, "0.70.0's own wall: {saved} on {cover}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("can't be rebuilt in this version") && said.contains("the wall must be thinner than 0.45 mm"), "{said}");
    assert!(said.contains("Wall came out differently"), "{said}");
    assert!((wall(&s).unwrap() - saved).abs() < 1e-6 && (area(&s, "Cover") - cover).abs() < 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(wall(&s), None, "the wall that can't be rebuilt");
    let mut fresh = Session::default();
    run(&mut fresh, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut fresh, "sketch.line", json!({"points": [[-20, -4], [20, -4], [20, 4], [-20, 4]], "closed": true}));
    run(&mut fresh, "sketch.finish", json!({}));
    run(&mut fresh, "solid.extrude", json!({"sketch": "S", "distance": 60, "body_name": "Cup"}));
    run(
        &mut fresh,
        "solid.cylinder",
        json!({"radius": 60, "height": 200, "base": [0, -100, 75], "axis": "Y", "operation": "cut", "targets": ["Cup"]}),
    );
    let high = 75.0 - (60.0f64 * 60.0 - 20.0 * 20.0).sqrt();
    let rim = json!([[20, 0, high], [0, 4, 15], [-20, 0, high], [0, -4, 15]]);
    run(&mut fresh, "surface.patch", json!({"edges": rim, "body": "Cup", "body_name": "Cover", "crown": 0.1}));
    let (rebuilt, now) = (area(&s, "Cover"), area(&fresh, "Cover"));
    assert!((rebuilt - now).abs() < 1e-6 && (now - cover).abs() > 0.1, "rebuilt as built here: {rebuilt} vs {now}, saved {cover}");
    run(&mut s, "surface.thicken", json!({"bodies": ["Cover"], "thickness": 0.4, "operation": "new", "body_name": "Thin"}));
    assert!(s.world_state().unwrap().body("Thin").is_some());
}

/// A curvature-continuous patch with crown 0.05 on a three-sided opening about 210 mm across in a
/// cylinder of radius 900 (`patch-crown-large-three-sides.json`): the finer fill a crown asks for
/// folds there, and the patch was refused, though the plain fill is made. The crown goes on that
/// one. A twentieth of the size has the finer fill. Either has more area than the same patch
/// without a crown, which is over the opening alone, and stitches into its floor.
#[test]
fn a_crowned_patch_on_a_large_three_sided_opening_is_made() {
    let steps: Vec<Value> = serde_json::from_str(include_str!("fixtures/patch-crown-large-three-sides.json")).unwrap();
    // Every length of the steps `by` as large; directions, the crown and names stay.
    fn sized(v: &Value, by: f64) -> Value {
        match v {
            Value::Number(n) => json!(n.as_f64().unwrap() * by),
            Value::Array(a) => a.iter().map(|x| sized(x, by)).collect(),
            Value::Object(o) => {
                let kept = |k: &str| matches!(k, "x_dir" | "y_dir" | "crown");
                Value::Object(o.iter().map(|(k, x)| (k.clone(), if kept(k) { x.clone() } else { sized(x, by) })).collect())
            }
            _ => v.clone(),
        }
    }
    for by in [1.0, 0.05] {
        let made = |crown: Option<f64>| {
            let mut s = Session::default();
            for step in &steps {
                let mut params = sized(&step["params"], by);
                if let (Some(c), Some(p)) = (crown, params.get_mut("crown")) {
                    *p = json!(c);
                }
                run(&mut s, step["command"].as_str().unwrap(), params);
            }
            s
        };
        let (plain, mut full) = (made(Some(0.0)), made(None));
        let (flat, raised) = (area(&plain, "Cover"), area(&full, "Cover"));
        assert!(raised > flat, "size {by}: {raised} against {flat} without a crown");
        run(&mut full, "surface.stitch", json!({"bodies": ["Floor", "Cover"], "body_name": "Whole"}));
        assert_eq!(full.world_state().unwrap().bodies.len(), 1, "size {by}: one sheet");
    }
}

/// A curvature-continuous patch with crown 0.2 on a six-sided opening about 14 mm across
/// (`patch-crown-six-sides-tight.json`), thickened by 0.4 mm to its lower side: 0.70.0 built that
/// wall, and it was refused for a kink where the change that joins the six pieces under the crown
/// rippled. The wall is the patch's area times 0.4 but for its bend, under 2 % here.
#[test]
fn a_crown_on_six_sides_has_no_ripple_where_its_pieces_join() {
    let mut s = Session::default();
    let steps: Vec<Value> = serde_json::from_str(include_str!("fixtures/patch-crown-six-sides-tight.json")).unwrap();
    for step in steps {
        run(&mut s, step["command"].as_str().unwrap(), step["params"].clone());
    }
    let flat = 0.4 * area(&s, "Cover");
    run(&mut s, "surface.thicken", json!({"bodies": ["Cover"], "thickness": -0.4, "operation": "new", "body_name": "Wall"}));
    let wall = solidcraft_kernel::measure(&s.world_state().unwrap().body("Wall").unwrap().body).unwrap().volume;
    assert!((wall - flat).abs() < 0.02 * flat, "{wall} on {flat}");
}

/// A steep crown on a three-sided opening, almost half the opening's size high, stitches into its
/// floor (#39087). A column of the patch's control net turned back by 170.3 degrees at its top,
/// past the 170 the check takes for a fold, though the surface nowhere folds. A stitch moves
/// nothing, so the whole has the two sheets' area.
#[test]
fn a_steeply_crowned_three_sided_patch_stitches_into_its_floor() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 600, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "H"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-600, 670.82039325], "end": [600, 670.82039325], "through": [0, 900]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "H", "curves": ["a1"], "distance": 1200, "body_name": "Floor"}));
    let hole = json!([[-14.733091198, 140.537201596], [-113.141484503, -84.656798268], [117.450686663, -78.569111049]]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.line", json!({"points": hole, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.trim", json!({"body": "Floor", "curves": {"sketch": "Hole"}, "keep": [[-560, -560, 704.556598152]]}));
    let edges = json!([
        [-63.937287851, 27.940201664, 897.726029044],
        [2.15460108, -81.612954659, 899.997420938],
        [51.358797733, 30.984045273, 898.533401658]
    ]);
    let crown = 0.497619857045825;
    run(&mut s, "surface.patch", json!({"edges": edges, "body": "Floor", "continuity": "g2", "body_name": "Cover", "crown": crown}));
    let sheets = area(&s, "Floor") + area(&s, "Cover");
    run(&mut s, "surface.stitch", json!({"bodies": ["Floor", "Cover"], "body_name": "Whole"}));
    let whole = area(&s, "Whole");
    assert!((whole - sheets).abs() < 1e-6 * sheets, "{whole} against {sheets}");
}
