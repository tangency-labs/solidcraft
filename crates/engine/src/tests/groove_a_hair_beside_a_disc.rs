//! A screwed groove and a disc of the groove's pitch, a hair narrower than it, screwed along its
//! roof. The two bodies' walls run about 0.00002 mm apart, and where the disc's edge crosses the
//! groove's beside a seam, the corner was moved onto that seam, further than the tolerance leaves
//! room for. 0.70.0 built these, 0.71.0 and 0.72.0 refused them. Now a refused one is tried again
//! with such corners between the two, as before.

use super::*;
use solidcraft_math::det::DetMath;
use std::f64::consts::PI;

struct Groove {
    /// The groove's middle radius, and half its width and height.
    mid: f64,
    width: f64,
    height: f64,
    pitch: f64,
    turns: f64,
    /// What the ring's sector spans, in degrees.
    sector: f64,
    /// How much narrower than the groove the disc is, to a side.
    hair: f64,
}

/// The volume left after `op` of the grooved sector and the disc's sweep, and what it is by
/// formula. The sector is a ring 1 mm past the groove on both sides, less the groove, whose every
/// section by a plane through the axis is the same rectangle. The disc lies flat and rises by the
/// pitch every turn, so its sweep holds `pi * radius^2 * pitch * turns`. Half of that lies past the
/// roof, and of it the sector's share of a turn lies in the ring:
/// `pi / 2 * radius^2 * pitch * sector / 360`.
fn combined(g: &Groove, op: &str) -> [f64; 2] {
    let (inner, outer) = (g.mid - g.width - 1.0, g.mid + g.width + 1.0);
    let half = g.pitch * (g.turns / 2.0 + 1.0) + g.height + 1.0;
    let radius = g.width - g.hair;
    let (sector, lift) = (g.sector.to_radians(), -g.pitch * g.turns / 2.0);
    let (y, x) = (-PI * g.turns).det_sin_cos();
    let mut s = Session::default();
    let coil = |s: &mut Session, sketch: &str, body: &str| {
        run(s, "sketch.finish", json!({}));
        run(s, "solid.coil", json!({"sketch": sketch, "base": [0, 0, 0], "axis": "z", "pitch": g.pitch, "turns": g.turns, "body_name": body}));
    };
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "R"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [inner, -half], "p1": [outer, half]}));
    run(&mut s, "sketch.finish", json!({}));
    let axis = json!({"origin": [0, 0, 0], "dir": [0, 0, 1]});
    run(&mut s, "solid.revolve", json!({"sketch": "R", "axis": axis, "angle": g.sector, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "axis": [0, 0, 1], "angle": format!("{} deg", -g.sector / 2.0)}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, lift], "x_dir": [x, y, 0], "y_dir": [0, 0, 1]}, "name": "Gs"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [g.mid - g.width, -g.height], "p1": [g.mid + g.width, g.height]}));
    coil(&mut s, "Gs", "G");
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["G"], "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, g.height + lift], "x_dir": [x, y, 0], "y_dir": [-y, x, 0]}, "name": "Ds"}));
    run(&mut s, "sketch.circle.center", json!({"center": [g.mid, 0], "radius": radius}));
    coil(&mut s, "Ds", "B");
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": op}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{op}: {m}");
    let grooved = sector * ((outer * outer - inner * inner) * half - 4.0 * g.mid * g.width * g.height);
    let common = radius * radius * g.pitch * sector / 4.0;
    let want = match op {
        "cut" => grooved - common,
        _ => grooved + PI * radius * radius * g.pitch * g.turns - common,
    };
    [bodies[0]["volume_mm3"].as_f64().unwrap(), want]
}

/// Run as the app runs a design, by its own "Certify Geometry", which is off.
#[track_caller]
fn builds(g: &Groove, op: &str) {
    let [got, want] = solidcraft_kernel::rigor::following_designs(|| combined(g, op));
    // the disc takes 0.35 mm3 or more, and a wall off by the tolerance over its whole face 0.0005
    assert!((got - want).abs() < 2e-3, "{op}: {got}, by formula {want}");
}

#[test]
fn a_groove_is_cut_deeper_by_a_disc_a_hair_narrower() {
    builds(&Groove { mid: 12.26, width: 0.89, height: 0.62, pitch: 2.505, turns: 1.217, sector: 40.0, hair: 1.9385093602130327e-5 }, "cut");
}

#[test]
fn a_disc_a_hair_narrower_joins_along_a_groove() {
    builds(&Groove { mid: 7.55, width: 1.37, height: 0.37, pitch: 2.641, turns: 1.327, sector: 60.0, hair: 1.6353266160453202e-5 }, "join");
}
