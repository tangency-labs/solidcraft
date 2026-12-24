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

/// #36153, a diagnosis that is not to be merged: each test below fails on purpose and says what
/// became of the issue's shells, all but the first two with one step of the surface intersection
/// left out. Each needs a process of its own (nextest).
///
/// The issue's design: a 60 mm square with 5 mm corners and a notch 20 wide and 10 deep, its
/// corners rounded with `r`, at z = 0, lofted to the square without the notch at z = -10, shelled
/// to `wall` with the face at z = `open` left out.
fn notched_loft([r, wall, open]: [f64; 3]) -> String {
    type Pt = [f64; 2];
    // an arc is its start, end, and centre; a line its two ends; in the issue's order
    let (low, high, out, inn) = (-30.0 + r, -20.0 - r, 10.0 + r, 10.0 - r);
    let corner: Vec<Pt> = vec![[-30.0, -25.0], [-25.0, -30.0], [-25.0, -25.0]];
    let corners: [Vec<Pt>; 3] = [
        vec![[25.0, -30.0], [30.0, -25.0], [25.0, -25.0]],
        vec![[30.0, 25.0], [25.0, 30.0], [25.0, 25.0]],
        vec![[-25.0, 30.0], [-30.0, 25.0], [-25.0, 25.0]],
    ];
    let sides: [Vec<Pt>; 3] = [vec![[30.0, -25.0], [30.0, 25.0]], vec![[25.0, 30.0], [-25.0, 30.0]], vec![[-30.0, 25.0], [-30.0, -25.0]]];
    let mut notched = vec![
        corner.clone(),
        vec![[-out, -30.0], [-10.0, low], [-out, low]],
        vec![[-inn, -20.0], [-10.0, high], [-inn, high]],
        vec![[10.0, high], [inn, -20.0], [inn, high]],
        vec![[10.0, low], [out, -30.0], [out, low]],
    ];
    notched.extend(corners.clone());
    notched.extend([
        vec![[-25.0, -30.0], [-out, -30.0]],
        vec![[-10.0, low], [-10.0, high]],
        vec![[-inn, -20.0], [inn, -20.0]],
        vec![[10.0, high], [10.0, low]],
        vec![[out, -30.0], [25.0, -30.0]],
    ]);
    notched.extend(sides.clone());
    // at 5 mm the notch's rounds meet
    notched.retain(|c| c.len() == 3 || c[0] != c[1]);
    let mut plain = vec![corner];
    plain.extend(corners);
    plain.push(vec![[-25.0, -30.0], [25.0, -30.0]]);
    plain.extend(sides);
    let outline = |id: usize, z: f64, curves: Vec<Vec<Pt>>| {
        let mut points = vec![json!({"id": "origin", "pos": [0.0, 0.0], "fixed": true})];
        let mut at: Vec<Pt> = vec![[0.0, 0.0]];
        let mut drawn = Vec::new();
        for c in &curves {
            let mut ids = Vec::new();
            for p in c {
                ids.push(at.iter().position(|q| q == p).unwrap_or(at.len()));
                if ids.last() == Some(&at.len()) {
                    points.push(json!({"id": format!("p{}", at.len()), "pos": p, "fixed": true}));
                    at.push(*p);
                }
            }
            let name = format!("k{}", drawn.len() + 1);
            drawn.push(match ids[..] {
                [a, b, c] => json!({"id": name, "construction": false, "type": "arc", "c": c, "a": a, "b": b}),
                _ => json!({"id": name, "construction": false, "type": "line", "a": ids[0], "b": ids[1]}),
            });
        }
        let plane = json!({"type": "custom", "plane": {"origin": [0.0, 0.0, z], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}});
        let sketch = json!({"points": points, "curves": drawn, "constraints": []});
        json!({"type": "sketch", "id": id, "name": format!("Sketch{id}"), "plane": plane, "component": 2, "sketch": sketch})
    };
    let section = |id: usize| json!({"sketch": id, "profiles": {"type": "points", "points": [[0.0, 20.0]]}});
    let one = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let loft = json!({"type": "loft", "id": 6, "name": "Loft6", "sections": [section(4), section(5)], "operation": "new_body", "component": 2});
    let wall = format!("{wall} mm");
    let shell = json!({"type": "shell", "id": 7, "name": "Shell7", "faces": [[0.0, 20.0, open]], "thickness": wall, "component": 2});
    let features = [outline(4, 0.0, notched), outline(5, -10.0, plain), loft, shell];
    let part = json!({"id": 3, "component": 2, "parent": 0, "name": "notch:1", "grounded": true, "transform": one});
    json!({"format": "solidcraft/96", "name": "notch", "units": "mm", "params": [], "features": features,
        "components": [{"id": 2, "name": "notch", "parent": 0}], "occurrences": [part]})
    .to_string()
}

/// The issue's refused shells: the notch's rounds, the wall, and the open face's height.
const REFUSED: [[f64; 3]; 7] =
    [[4.0, 1.0, -10.0], [4.0, 0.8, -10.0], [4.0, 1.2, -10.0], [3.5, 1.0, -10.0], [4.5, 1.0, -10.0], [5.0, 1.5, -10.0], [5.0, 2.0, -10.0]];

/// Builds the shells `cases` with the steps `switches` names left out and says what came out: one
/// line a shell, then the refused ones' curves and the traces that end within 0.05 mm of theirs.
fn probe_shells(switches: u32, cases: &[[f64; 3]]) {
    use cad_geom::probe_36153 as probe;
    let (mut short, mut long) = (Vec::new(), Vec::new());
    for case in cases {
        probe::set(probe::ON | switches);
        let mut s = crate::session_new(solidcraft_doc::Document::from_json(&notched_loft(*case)).unwrap());
        let said = s.execute("inspect.measure", &json!({})).unwrap_or_else(|e| json!(e.to_string()));
        probe::set(0);
        let lines = probe::take();
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        let body = &said["bodies"][0];
        short.push(format!("[rounds, wall, open] {case:?}: volume {} {} errors {errors:?}", body["volume_mm3"], body["kernel"]));
        let failed: Vec<[f64; 3]> = lines.iter().filter(|(_, l)| l.starts_with("FAILED EDGE")).filter_map(|(at, _)| *at).collect();
        let near = |p: &[f64; 3]| failed.iter().any(|q| p.iter().zip(q).all(|(a, b)| (a - b).abs() < 0.05));
        long.push(format!("=== {case:?}"));
        long.extend(lines.into_iter().filter(|(at, _)| at.as_ref().is_none_or(near)).map(|(_, line)| line));
    }
    panic!("#36153 probe, switches {switches}:\n{}\n\n{}", short.join("\n"), long.join("\n"));
}

macro_rules! probes {
    ($($name:ident: $switches:expr, $cases:expr;)*) => { $(#[test] fn $name() { probe_shells($switches, $cases); })* };
}

// 0.65.0 builds the first refused one: 5548.189 mm³. 0.68.0 builds the ones beside them:
// 2840.14, 5554.43, 5541.45, and 5740.89 mm³.
probes! {
    probe_36153_the_kernel_as_it_is: 0, &REFUSED;
    probe_36153_the_shells_beside_them: 0, &[[4.0, 0.5, -10.0], [3.0, 1.0, -10.0], [5.0, 1.0, -10.0], [4.0, 1.0, 0.0]];
    probe_36153_no_end_on_a_shared_boundary: cad_geom::probe_36153::NO_SHARED_END, &REFUSED;
    probe_36153_a_shared_end_with_the_previous_tangent: cad_geom::probe_36153::SHARED_END_PREV_TANGENT, &REFUSED;
    probe_36153_a_shared_end_within_one_tolerance: cad_geom::probe_36153::SHARED_END_ONE_TOL, &REFUSED;
    probe_36153_spans_as_fast_as_their_steps: cad_geom::probe_36153::STEP_SPEED, &REFUSED;
    probe_36153_node_ends_as_traced: cad_geom::probe_36153::NO_NODE_ENDS, &REFUSED;
}
