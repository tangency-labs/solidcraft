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
