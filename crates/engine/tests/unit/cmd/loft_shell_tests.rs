//! Shells of lofts between a circle and a square, rectangle or hexagon, with one or both ends
//! open.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A section of the loft, centred on the Z axis.
enum Section {
    Circle(f64),
    Rectangle(f64, f64),
    /// A regular polygon with this many corners, at this distance from the axis.
    Polygon(usize, f64),
}
use Section::{Circle, Polygon, Rectangle};

fn sketch(s: &mut Session, section: &Section, z: f64) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    let mut points = match *section {
        Circle(r) => {
            run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
            run(s, "sketch.finish", json!({}));
            return;
        }
        Rectangle(x, y) => vec![[-x, -y], [x, -y], [x, y], [-x, y]],
        Polygon(n, r) => (0..n)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                [r * a.det_cos(), r * a.det_sin()]
            })
            .collect(),
    };
    points.push(points[0]);
    run(s, "sketch.line", json!({"points": points}));
    run(s, "sketch.finish", json!({}));
}

/// #36869: these walls build in 0.69.0, with these volumes. The insides of two neighbouring
/// sides touch at a point near the open end, where the curves along which they meet cross. A
/// curve that ran through that point came out as two halves pointing different ways there, so
/// they were not joined into the one edge the wall needs, and the shell was refused.
#[test]
fn lofts_between_a_circle_and_a_polygon_shell_to_the_volumes_of_0_69_0() {
    shells_to(&[
        (Circle(10.0), Rectangle(8.0, 8.0), 8.0, 2.0, true, 901.3672),
        (Rectangle(10.0, 10.0), Circle(5.0), 20.0, 2.0, true, 1978.8586),
        (Rectangle(10.0, 6.0), Circle(8.0), 8.0, 2.0, true, 803.6189),
        (Polygon(6, 10.0), Circle(5.0), 20.0, 2.0, true, 1578.6656),
        (Polygon(6, 10.0), Circle(5.0), 20.0, 0.5, false, 559.5364),
    ]);
}

/// Walls 0.69.0 refused: here the halves pointing different ways are the ones that build, so
/// what #36869 needs may not be asked of every shell.
#[test]
fn a_loft_from_an_octagon_to_a_circle_still_shells() {
    shells_to(&[(Polygon(8, 10.0), Circle(9.0), 25.0, 0.4, false, 677.2039), (Polygon(8, 10.0), Circle(8.6), 25.0, 0.36, false, 600.369)]);
}

/// Shells the loft from the first section to the second, `height` above it, to a wall inside it,
/// open at the top and, where asked, at the bottom, and compares the volume.
fn shells_to(cases: &[(Section, Section, f64, f64, bool, f64)]) {
    for (n, (low, high, height, wall, both, want)) in cases.iter().enumerate() {
        let mut s = crate::session();
        sketch(&mut s, low, 0.0);
        sketch(&mut s, high, *height);
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}]}));
        let mut faces = vec![[0.0, 0.0, *height]];
        if *both {
            faces.push([0.0; 3]);
        }
        run(&mut s, "solid.shell", json!({"faces": faces, "thickness": wall}));
        let said = run(&mut s, "inspect.measure", json!({}));
        let got = said["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 2e-4, "case {n}: {got} mm³, not {want}");
    }
}

/// `loft-shell-wall-refused-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI: the first
/// loft above, its wall the parameter `wall`, built at 0.5 mm and then changed to 2 mm, which
/// 0.70.0 refused. Opened, the part is shown as saved, unshelled; the rebuild says it came out
/// differently, and Undo shows the wall.
#[test]
fn a_wall_refused_by_0_70_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-shell-wall-refused-0.70.0.sc");
    let mut s = crate::session();
    let said = run(&mut s, "doc.open", json!({"path": path})).to_string();
    let volume = |s: &mut crate::Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let unshelled = volume(&mut s);
    assert!((unshelled - 2285.1128).abs() < 2e-4, "{unshelled}");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let walled = volume(&mut s);
    assert!((walled - 901.3672).abs() < 2e-4, "{walled}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// Two insides that nearly touch cross along two curves with the same ends, one of which is the
/// wall's edge. Along the other, this 0.3 mm wall is up to 0.363 mm thick and the solid 0.408 mm³
/// too large, with nothing else to show it: such a wall is refused or right, never that. The
/// right volume is that of the walls a little thinner and thicker, and 0.69.0's (670.3375) to
/// 2e-6 of it. The points are as they were found: rounded, they no longer show it.
#[test]
fn a_wall_never_follows_the_wrong_one_of_two_crossings() {
    let octagon = [
        [15.117591313417599, 0.0],
        [10.68975133292443, 10.689751332924429],
        [9.256854906397347e-16, 15.117591313417599],
        [-10.689751332924429, 10.68975133292443],
        [-15.117591313417599, 1.8513709812794694e-15],
        [-10.689751332924432, -10.689751332924429],
        [-2.777056471919204e-15, -15.117591313417599],
        [10.689751332924427, -10.689751332924432],
    ];
    let five = [
        [10.662933580779681, 0.0],
        [2.544280312305975, 7.830489631143211],
        [-7.087905085587127, 5.149664479144526],
        [-7.092999655529209, -5.1533659008693435],
        [2.5889537392478643, -7.967980301791472],
        [10.662933580779681, 0.0],
    ];
    let six = [
        [11.96234963616174, 0.0],
        [6.3174123342834, 10.942079135341146],
        [-5.850828820074923, 10.133932782758038],
        [-9.286527854064735, 1.1372716611673117e-15],
        [-5.678105617593595, -9.834767420414353],
        [5.442706098573508, -9.427043493394295],
        [11.96234963616174, 0.0],
    ];
    let mut s = crate::session();
    let on =
        |s: &mut Session, x: f64, z: f64| run(s, "sketch.create", json!({"plane": {"origin": [x, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    on(&mut s, 0.0, 0.0);
    run(&mut s, "sketch.line", json!({"points": octagon, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    on(&mut s, 0.0, 11.777118879906025);
    run(&mut s, "sketch.spline.fit_point", json!({"points": five}));
    run(&mut s, "sketch.finish", json!({}));
    on(&mut s, 2.817892100313278, 23.55423775981205);
    run(&mut s, "sketch.spline.fit_point", json!({"points": six}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}]}));
    let made = s.execute("solid.shell", &json!({"faces": [[0.3, 0.1, 23.55423775981205]], "thickness": 0.3}));
    if made.is_ok() {
        let got = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - 670.3364).abs() < 0.01, "{got} mm³");
    }
}

/// #37584: `loft-shell-wrong-wall-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI, a loft
/// from a slot through a circle to a pentagon with a 0.4604091 mm wall. 0.70.0 closed the wall
/// along the wrong one of two crossings, up to 0.089 mm too thick there, and the solid came out
/// 0.4567 mm³ (0.11%) too large with nothing said. Opened, the part is shown as saved; the rebuild
/// says it came out differently, and Undo shows the right wall. The right volumes were measured
/// on the solids: every point of the inside lies one wall from the outside.
#[test]
fn a_wall_built_along_the_wrong_crossing_by_0_70_0_is_right_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-shell-wrong-wall-0.70.0.sc");
    let mut s = crate::session();
    let said = run(&mut s, "doc.open", json!({"path": path})).to_string();
    let volume = |s: &mut crate::Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let saved = volume(&mut s);
    assert!((saved - 413.3898).abs() < 2e-4, "{saved}");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 412.9331).abs() < 2e-4, "{rebuilt}");
    // the issue's other walls that came out wrong the first time, and one 0.70.0 refuses
    for (wall, want) in [(0.4536383, 407.1733), (0.4649229, 416.7678), (0.442, 397.2513)] {
        run(&mut s, "timeline.edit", json!({"feature": "Shell1", "set": {"thickness": wall}}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 2e-4, "{wall} mm: {got} mm³, not {want}");
    }
}

/// #37881: two lofts whose shells SolidCraft 0.70.0 built with part of a wall too thick, by up to
/// 0.040 and 0.029 mm, with nothing said. Along the seam of two of the walls their angle changes
/// sign, and past that their inside faces cross three times side by side; the intersection did not
/// give the crossing at the seam, the right one. `loft-shell-seam-crossing-0.70.0.sc`, saved by the
/// 0.70.0 release CLI, is shown as saved, and the rebuild behind Undo is right;
/// `loft-shell-seam-crossing.sc` has only its history, and 0.70.0 gives it 482.1529 mm³. Walls
/// beside them are right too. The right volumes were measured on the solids: every point of the
/// inside lies one wall from the outside.
#[test]
fn a_wall_built_beside_its_seam_by_0_70_0_is_right_when_rebuilt() {
    let volume = |s: &mut crate::Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    for (file, saved, want, others) in [
        ("loft-shell-seam-crossing-0.70.0.sc", Some(1324.7206), 1324.4569, [(0.77787, 1312.1934), (0.79, 1331.4059)]),
        // (0.70.0 refuses 0.3 mm)
        ("loft-shell-seam-crossing.sc", None, 482.0339, [(0.3, 455.6913), (0.33, 499.5338)]),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = crate::session();
        let said = run(&mut s, "doc.open", json!({"path": path})).to_string();
        if let Some(saved) = saved {
            let shown = volume(&mut s);
            assert!((shown - saved).abs() < 2e-4, "{file}: {shown}");
            assert!(said.contains("came out differently") && said.contains("Undo"), "{file}: {said}");
            run(&mut s, "edit.undo", json!({}));
        }
        let rebuilt = volume(&mut s);
        assert!((rebuilt - want).abs() < 2e-4, "{file}: {rebuilt}");
        for (wall, want) in others {
            run(&mut s, "timeline.edit", json!({"feature": "Shell1", "set": {"thickness": wall}}));
            let got = volume(&mut s);
            assert!((got - want).abs() < 2e-4, "{file}, {wall} mm: {got} mm³, not {want}");
        }
    }
}

/// Two lofts found beside #37584 and #37881 that 0.70.0 builds and must go on building. The first
/// shell is refused with an edge's offset redrawn from its seam (the redrawn end is 0.067 mm off
/// its neighbours'), and is then made as the intersection gave the edges. The second, a sheet
/// thickened by 0.052866 mm, is refused with a crossing found twice counted once (it bends too
/// tightly where the two halves join), so only a shell's edges are taken that way.
#[test]
fn a_shell_refused_with_a_redrawn_edge_is_made_as_before() {
    for (file, want) in [("loft-shell-redrawn-edge-refused.json", 2199.9138), ("loft-sheet-thickened-0.0529.json", 41.2457)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let steps: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut s = crate::session();
        for step in &steps {
            run(&mut s, step["command"].as_str().unwrap(), step["params"].clone());
        }
        let said = run(&mut s, "inspect.measure", json!({}));
        let got = said["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 2e-4, "{file}: {got} mm³, not {want}");
    }
}
