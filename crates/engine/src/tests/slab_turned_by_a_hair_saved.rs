use super::*;

/// Each body's volume, largest first.
fn volumes(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let mut v: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    v.sort_by(|a, b| b.total_cmp(a));
    v
}

/// #39505: a slab against the side of a 10 x 6 x 2 block, 3e-6 in it at one end and 1.2e-5 off it
/// at the other, joined to it. The two sides are one within the tolerance all along the slab, so
/// the join is one body of 120 + 4 mm³. `slab-turned-by-a-hair-0.71.0.sc`, the same steps saved by
/// SolidCraft 0.71.0, holds the block and the slab as two bodies: the design opens as saved, the
/// note says that it came out differently, and Undo shows the one body.
#[test]
fn a_slab_turned_by_a_hair_joins_the_block_0_71_0_kept_it_from() {
    let near = |got: Vec<f64>, want: &[f64], what: &str| {
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-4), "{what}: {got:?} against {want:?}");
    };
    let mut fresh = Session::default();
    run(&mut fresh, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 6, "height": 2, "body_name": "Block"}));
    run(&mut fresh, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "SBar"}));
    run(&mut fresh, "sketch.line", json!({"points": [[1, 5.999997], [2, 6.000012], [2, 8], [1, 8]], "closed": true}));
    run(&mut fresh, "sketch.finish", json!({}));
    run(&mut fresh, "solid.extrude", json!({"sketch": "SBar", "distance": 2, "operation": "new", "body_name": "Bar"}));
    run(&mut fresh, "solid.combine", json!({"target": "Block", "tools": ["Bar"], "operation": "join"}));
    near(volumes(&mut fresh), &[124.0], "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/slab-turned-by-a-hair-0.71.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(volumes(&mut opened), &[120.0, 4.0], "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(volumes(&mut opened), &[120.0, 4.0], "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(volumes(&mut opened), &[124.0], "rebuilt");
}
