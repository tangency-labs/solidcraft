//! A ball on the axis of a tube of its own radius, swept from a circle a little off square to the
//! path (#35904). The two are nearly tangent along two great circles.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;

use cad_geom::det::DetMath as _;
use serde_json::{Value, json};

use crate::Session;

/// A tube of radius `radius` swept `length` along x from the origin, its circle `degrees` off
/// square to the path and turned `turned` radians about it, and a ball of its radius centred on
/// the path at `ball`.
struct Part {
    radius: f64,
    degrees: f64,
    length: f64,
    ball: f64,
    turned: f64,
}

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn volume(s: &mut Session, body: &str) -> f64 {
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body(body).unwrap().body);
    assert!(check.ok(), "{check:?}");
    run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

impl Part {
    /// The volumes of the tube and the ball, and of what they share. The tube is the lines along
    /// the path through each point `p` of the circle's disc. With `q` the part of `p` along the
    /// path, the line is in the ball from `ball - q - h` to `ball - q + h`, where
    /// `h^2 = q^2 + radius^2 - |p|^2`, and in the tube from 0 to `length`. The shared lengths are
    /// summed over the disc, seen along the path. `|p| = radius sin u` keeps the sum smooth at
    /// the rim.
    fn volumes(&self) -> [f64; 3] {
        const N: usize = 1500;
        let (sin, cos) = self.degrees.to_radians().det_sin_cos();
        let mut shared = 0.0;
        for i in 0..N {
            let (s, c) = (PI * (i as f64 + 0.5) / (2 * N) as f64).det_sin_cos();
            let rho = self.radius * s;
            let ring = rho * self.radius * c * PI / (2 * N) as f64;
            for j in 0..256 {
                let q = rho * (PI * (f64::from(j) + 0.5) / 128.0).det_cos() * sin;
                let h = (q * q + self.radius * self.radius - rho * rho).sqrt();
                let line = (self.ball - q + h).min(self.length) - (self.ball - q - h).max(0.0);
                shared += line.max(0.0) * ring * PI / 128.0;
            }
        }
        let area = PI * self.radius * self.radius;
        [area * self.length * cos, 4.0 * area * self.radius / 3.0, shared * cos]
    }

    /// The two bodies, `Tube` and `Ball`.
    fn bodies(&self) -> Session {
        let (sin, cos) = self.degrees.to_radians().det_sin_cos();
        let (st, ct) = self.turned.det_sin_cos();
        let plane = json!({"origin": [0, 0, 0], "x_dir": [0.0, -st, ct], "y_dir": [-sin, cos * ct, cos * st]});
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [self.length, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "Section"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": self.radius}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.sweep",
            json!({"sketch": "Section", "path_sketch": "Path", "path": ["l1"], "operation": "new", "name": "Tube", "body_name": "Tube"}),
        );
        run(&mut s, "solid.sphere", json!({"radius": self.radius, "center": [self.ball, 0, 0], "operation": "new", "body_name": "Ball"}));
        s
    }

    /// `operation` leaves `want` of `target`.
    fn gives(&self, target: &str, operation: &str, want: f64) {
        let tool = if target == "Tube" { "Ball" } else { "Tube" };
        let mut s = self.bodies();
        run(&mut s, "solid.combine", json!({"target": target, "tools": [tool], "operation": operation}));
        let got = volume(&mut s, target);
        assert!((got - want).abs() < 1e-5 * want, "{operation} at {}°: {got}, want {want}", self.degrees);
    }
}

/// The app's own mode, as the parts were found.
fn as_the_app<R>(f: impl FnOnce() -> R) -> R {
    solidcraft_kernel::rigor::following_designs(f)
}

/// The general intersection builds these, and the exact circles alone lose them.
#[test]
fn a_ball_on_a_tilted_tube_that_built_before_still_builds() {
    as_the_app(|| {
        let middle = Part { radius: 1.0, degrees: 0.1, length: 20.964, ball: 10.482, turned: 3.092 };
        let [_, _, shared] = middle.volumes();
        middle.gives("Tube", "intersect", shared);
        let end = Part { radius: 1.0, degrees: 0.01, length: 23.781, ball: 23.781, turned: 0.7 };
        let [_, ball, shared] = end.volumes();
        end.gives("Ball", "cut", ball - shared);
    });
}

/// The general intersection refuses these or, for the last, gives the whole tube, 62.83 mm³: the
/// exact circles build them.
#[test]
fn a_ball_on_a_tilted_tube_is_joined_cut_and_intersected() {
    as_the_app(|| {
        let part = Part { radius: 1.0, degrees: 0.5, length: 20.0, ball: 20.0, turned: 0.0 };
        let [tube, ball, shared] = part.volumes();
        part.gives("Tube", "join", tube + ball - shared);
        part.gives("Tube", "cut", tube - shared);
        part.gives("Ball", "cut", ball - shared);
        part.gives("Tube", "intersect", shared);
        let part = Part { degrees: 0.75, ..part };
        part.gives("Tube", "intersect", part.volumes()[2]);
    });
}

/// The ball's centre is 0.000012 mm before the tube's end. The exact circles gave the whole tube
/// for the intersection, 21.4625 mm³ where the ball holds 4.19. It has the right volume or is
/// refused, and then both bodies are as they were.
#[test]
fn a_ball_a_hair_before_the_end_of_a_tilted_tube_is_never_the_whole_tube() {
    as_the_app(|| {
        let part = Part { radius: 1.0, degrees: 0.5, length: 6.832, ball: 6.831_988_117_447_076, turned: 0.0 };
        let [tube, ball, shared] = part.volumes();
        let mut s = part.bodies();
        if s.execute("solid.combine", &json!({"target": "Tube", "tools": ["Ball"], "operation": "intersect"})).is_ok() {
            let got = volume(&mut s, "Tube");
            assert!((got - shared).abs() < 1e-5 * shared, "{got}, want {shared}");
        } else {
            for (body, want) in [("Tube", tube), ("Ball", ball)] {
                let got = volume(&mut s, body);
                assert!((got - want).abs() < 1e-5 * want, "{body}: {got}, want {want}");
            }
        }
    });
}
