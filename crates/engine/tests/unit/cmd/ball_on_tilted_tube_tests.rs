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

/// The same two parts, the ball or the tube as one of two tools of a cut: those cuts are judged
/// later, together. Each has the right volume or is refused, and then the target is as it was. The
/// second tool is a block: it takes half of 1 mm of the tube, or the ball's cap beyond 0.5 mm.
#[test]
fn a_ball_on_a_tilted_tube_is_one_of_two_tools_of_a_cut() {
    as_the_app(|| {
        for (degrees, length, at) in [(0.5, 6.832, 6.831_988_117_447_076), (0.5, 20.0, 20.0), (0.75, 20.0, 20.0)] {
            let part = Part { radius: 1.0, degrees, length, ball: at, turned: 0.0 };
            let [tube, ball, shared] = part.volumes();
            let half = PI * degrees.to_radians().det_cos() / 2.0;
            let cap = PI * 0.25 * 2.5 / 3.0;
            for (target, tool, corner, whole, want) in
                [("Tube", "Ball", [2.0, -2.0, 0.0], tube, tube - shared - half), ("Ball", "Tube", [at + 0.5, -2.0, -2.0], ball, ball - shared - cap)]
            {
                for tools in [[tool, "Block"], ["Block", tool]] {
                    let mut s = part.bodies();
                    run(
                        &mut s,
                        "solid.box",
                        json!({"corner": corner, "length": 1, "width": 4, "height": 4, "operation": "new", "body_name": "Block"}),
                    );
                    let made = s.execute("solid.combine", &json!({"target": target, "tools": tools, "operation": "cut"}));
                    let got = volume(&mut s, target);
                    let want = if made.is_ok() { want } else { whole };
                    assert!((got - want).abs() < 1e-5 * want, "{target} less {tools:?} at {degrees}°: {got}, want {want}, {made:?}");
                }
            }
        }
    });
}

/// The tube stands on a block of 4,040,000 mm³: the ball's 4 mm³ are asked for beside that.
#[test]
fn a_ball_on_a_tilted_tube_on_a_large_block_is_joined_and_cut() {
    as_the_app(|| {
        let part = Part { radius: 1.0, degrees: 0.5, length: 20.0, ball: 20.0, turned: 0.0 };
        let [tube, ball, shared] = part.volumes();
        // (1 mm of the tube is inside the block)
        let stand = 4_040_000.0 + tube * 19.0 / 20.0;
        for (operation, want) in [("join", stand + ball - shared), ("cut", stand - shared)] {
            let mut s = part.bodies();
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-100, -100, -100], "length": 101, "width": 200, "height": 200, "operation": "new", "body_name": "Block"}),
            );
            run(&mut s, "solid.combine", json!({"target": "Tube", "tools": ["Block"], "operation": "join"}));
            run(&mut s, "solid.combine", json!({"target": "Tube", "tools": ["Ball"], "operation": operation}));
            let got = volume(&mut s, "Tube");
            assert!((got - want).abs() < 0.05, "{operation}: {got}, want {want}");
        }
    });
}

/// The tube leaves two equal slivers of the ball, together 0.00011 mm³ and 0.00000051 mm³. The exact
/// circles made one of the two. So little is refused; were it made, both would have to be there.
#[test]
fn a_ball_cut_to_two_slivers_by_a_tilted_tube_keeps_both_or_stays_whole() {
    as_the_app(|| {
        for part in [
            Part { radius: 5.378, degrees: 0.4194, length: 24.885, ball: 16.073_148_262_413_632, turned: 0.336_080_038_744_593_25 },
            Part { radius: 1.0, degrees: 0.3785, length: 8.889, ball: 4.4445, turned: 1.498_227_374_789_094 },
        ] {
            let [_, ball, shared] = part.volumes();
            let mut s = part.bodies();
            let made = s.execute("solid.combine", &json!({"target": "Ball", "tools": ["Tube"], "operation": "cut"}));
            let got = volume(&mut s, "Ball");
            if made.is_ok() {
                let want = ball - shared;
                assert!((got - want).abs() < 0.1 * want, "{}°: {got:e}, want {want:e}", part.degrees);
            } else {
                assert!((got - ball).abs() < 1e-6 * ball, "{}°: {got}, want {ball}", part.degrees);
            }
        }
    });
}

/// The ball stands out beside the tube in two slivers, 0.0006 mm at the thickest, and past its end.
/// The exact circles left one sliver out, 0.00047 mm³. The volume is the sum of `Part::volumes`,
/// split where the ball leaves the tube's end.
#[test]
fn a_ball_joined_near_the_end_of_a_tilted_tube_keeps_both_slivers() {
    as_the_app(|| {
        let part = Part { radius: 5.042, degrees: 0.9208, length: 28.441, ball: 28.391_570_239_116_586, turned: 0.120_057_545_874_944 };
        let mut s = part.bodies();
        run(&mut s, "solid.combine", json!({"target": "Tube", "tools": ["Ball"], "operation": "join"}));
        let got = volume(&mut s, "Tube");
        assert!((got - 2_535.648_076_6).abs() < 0.000_05, "{got}");
    });
}

/// A ball joined to each end of the tube: at these lengths the second join left out one sliver, up
/// to 0.2 mm thick, without a word. The volume is the tube, the two balls and what each shares
/// with the tube taken off.
#[test]
fn a_ball_joined_to_each_end_of_a_tilted_tube_keeps_every_sliver() {
    as_the_app(|| {
        for (degrees, radius, length) in [(5.0, 5.588, 39.041), (6.0, 9.19, 36.527), (8.0, 5.588, 41.504), (12.0, 9.281, 55.365)] {
            let part = Part { radius, degrees, length, ball: length, turned: 0.0 };
            let [tube, ball, shared] = part.volumes();
            let [_, _, more] = Part { ball: 0.0, ..part }.volumes();
            let want = tube + 2.0 * ball - shared - more;
            let mut s = part.bodies();
            run(&mut s, "solid.combine", json!({"target": "Tube", "tools": ["Ball"], "operation": "join"}));
            run(&mut s, "solid.sphere", json!({"radius": radius, "center": [0, 0, 0], "operation": "join", "targets": ["Tube"]}));
            let got = volume(&mut s, "Tube");
            assert!((got - want).abs() < 1e-6 * want, "{degrees}°: {got}, want {want}");
        }
    });
}

/// The ball at the tube's end, cut out of it. With the ball turned about its centre the cut took the
/// wrong one of the two circles and left the tube `8/9 (a r)^3` short, `a` the tilt: the exact
/// circles, which are right here, have to come first. `want` is the tube less what `Part::volumes`
/// sums, by Gauss' rule of 200 points over the radius: that sum itself is several slivers off.
#[test]
fn a_ball_cut_out_of_the_end_of_a_tilted_tube_takes_no_sliver_too_much() {
    as_the_app(|| {
        for (part, want) in [
            (Part { radius: 9.304, degrees: 0.25, length: 27.539_84, ball: 27.539_84, turned: 0.0 }, 5_802.575_898_874),
            (Part { radius: 1.0, degrees: 2.0, length: 13.4, ball: 13.4, turned: 5.714_930_384_087_785 }, 39.977_339_690),
            (Part { radius: 2.643, degrees: 1.0, length: 22.703_37, ball: 22.703_37, turned: 0.0 }, 459.491_683_190),
        ] {
            let width = part.degrees.to_radians() * part.radius;
            let sliver = 8.0 / 9.0 * width * width * width;
            let mut s = part.bodies();
            run(&mut s, "solid.combine", json!({"target": "Tube", "tools": ["Ball"], "operation": "cut"}));
            let got = volume(&mut s, "Tube");
            assert!((got - want).abs() < 0.1 * sliver, "{}°: {got}, want {want}, a sliver is {sliver:e}", part.degrees);
        }
    });
}

/// A tube swept onto a ball that stands out past the tube's start, tilted by 0.01°. With the ball
/// turned the union lost the cap out there, 187 mm³, and passed every check. The volume is the one
/// of a round tube, which the tilt changes by less than 0.0001 mm³: the tube, the ball, less the
/// ball without its two caps past the tube's ends.
#[test]
fn a_tilted_tube_joined_to_a_ball_keeps_the_cap_past_its_start() {
    as_the_app(|| {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [-13.980612124071865, 9.618572455014037]]}));
        run(&mut s, "sketch.finish", json!({}));
        let plane = json!({
            "origin": [0, 0, 0],
            "x_dir": [-0.40094127490441256, -0.5827688542333987, -0.7068426675106109],
            "y_dir": [-0.4007857121153391, -0.582234819312589, 0.7073707854755082],
        });
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "Section"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 11.867}));
        run(&mut s, "sketch.finish", json!({}));
        let center = [-7.8672894799656525, 5.412645255877378, 0.0];
        run(&mut s, "solid.sphere", json!({"radius": 11.867, "center": center, "operation": "new", "body_name": "Ball"}));
        run(
            &mut s,
            "solid.sweep",
            json!({"sketch": "Section", "path_sketch": "Path", "path": ["l1"], "name": "Tube", "operation": "join", "targets": ["Ball"]}),
        );
        let got = volume(&mut s, "Ball");
        assert!((got - 8_340.006_28).abs() < 0.001, "{got}");
    });
}
