use super::*;

/// A block with its top edge at `x = 0` chamfered, an upright hole at `y = 20.029` through the
/// slanted face and the top, and a chamfer on the hole's rim on the slanted face.
struct Part {
    block: [f64; 3],
    slant: f64,
    hole_x: f64,
    radius: f64,
    chamfer: f64,
}

const HOLE_Y: f64 = 20.029;

/// The reported part.
const REPORTED: Part = Part { block: [45.0, 30.0, 15.0], slant: 5.93, hole_x: 4.314, radius: 2.011, chamfer: 0.739 };

/// What the chamfer of 0.739 takes off the rim. At the angle `f` round the hole the wall and the
/// slanted face have their outward normals `b` apart, `cos b = cos f / sqrt(2)`; a chamfer of
/// distance `d` touches both where a ball of radius `d / tan(b / 2)` inside the material does, and
/// the straight lines between the two touching points make its face. This is the volume between
/// it and the two faces, below the top at `z = 15`, integrated all round the hole from that alone,
/// not read from a build. The rim is only 0.395 higher than the top where it is highest, so the
/// chamfer is below the top there too: it goes on past the rim's ends, all the way round.
const TAKEN: f64 = 3.68544;

/// `part`, turned `turn` degrees about the hole's upright line before the hole is drilled. Returns
/// what the rim's chamfer took off.
fn slanted_rim_chamfered(s: &mut Session, part: &Part, turn: f64) -> f64 {
    let &Part { block: [length, width, height], slant, hole_x, radius, chamfer } = part;
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": length, "width": width, "height": height, "operation": "new", "body_name": "A"}));
    run(s, "solid.chamfer", json!({"edges": [[0, width / 2.0, height]], "distance": slant}));
    if turn != 0.0 {
        run(s, "solid.move", json!({"bodies": ["A"], "axis": [0, 0, 1], "origin": [hole_x, HOLE_Y, 0], "angle": format!("{turn} deg")}));
    }
    run(
        s,
        "solid.cylinder",
        json!({"base": [hole_x, HOLE_Y, -1], "axis": [0, 0, 1], "radius": radius, "height": 40, "operation": "cut", "targets": ["A"]}),
    );
    let before = volume(s);
    let at = (180.0 + turn).to_radians();
    let pick = [hole_x + radius * solidcraft_math::det::cos(at), HOLE_Y + radius * solidcraft_math::det::sin(at), height - slant + hole_x - radius];
    run(s, "solid.chamfer", json!({"edges": [pick], "distance": chamfer}));
    before - volume(s)
}

/// #38749: the chamfer's lower line runs under the short arc the top leaves of the hole's end, so
/// its two ends run into each other. It was made with one offset for the whole rim instead, which
/// took 1.081. `turn` moves the hole's seam round the rim.
#[test]
fn a_chamfer_that_meets_itself_under_the_top_has_its_size() {
    for turn in [0.0, 80.0, 160.0, 320.0] {
        let mut s = Session::default();
        let got = slanted_rim_chamfered(&mut s, &REPORTED, turn);
        assert!((got - TAKEN).abs() < 1e-3, "turned {turn}: took {got}");
        // the block's six faces, the slanted one, the hole's wall and the chamfer: whole, in one
        // piece, or in two where the seam cuts the rim
        let faces = run(&mut s, "inspect.measure", json!({}))["total"]["faces"].as_u64().unwrap();
        assert!((9..=10).contains(&faces), "turned {turn}: {faces} faces");
    }
}

/// #38749: another such part, turned so that a seam splits the whole rim the chamfer is made on
/// into two edges. What it takes is worked out as [`TAKEN`] is.
#[test]
fn a_chamfer_that_meets_itself_has_its_size_where_a_seam_splits_the_rim() {
    let part = Part { block: [45.0, 40.0, 17.73], slant: 7.344, hole_x: 4.949, radius: 2.584, chamfer: 0.625 };
    for turn in [120.0, 280.0] {
        let got = slanted_rim_chamfered(&mut Session::default(), &part, turn);
        assert!((got - 3.4403).abs() < 1e-3, "turned {turn}: took {got}");
    }
}

/// #38749: `chamfer-hole-rim-round-under-the-top-0.69.0.sc`, saved by SolidCraft 0.69.0, is
/// [`REPORTED`] with no turn. It opens as saved, the note says A came out
/// differently, and Undo shows the chamfer of its set size.
#[test]
fn a_chamfer_0_69_0_made_too_small_under_the_top_gets_its_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-hole-rim-round-under-the-top-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (drilled, saved) = (19552.585683052854, 19551.505065712005);
    assert!((volume(&mut s) - saved).abs() < 1e-6, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = drilled - volume(&mut s);
    assert!((got - TAKEN).abs() < 1e-3, "rebuilt: took {got}");
}
