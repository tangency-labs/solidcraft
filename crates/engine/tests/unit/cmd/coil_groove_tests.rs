//! A disc coiled along a groove that a coil cut, as wide as the groove or a hair narrower.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::{PI, TAU};

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn volume(s: &mut Session) -> f64 {
    let said = run(s, "inspect.measure", json!({}));
    said["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "A").unwrap()["volume_mm3"].as_f64().unwrap()
}

/// #38396: the disc lies flat on the groove's floor or roof, so its rim runs beside the groove's
/// wall. In the first three cases it does so at 2e-5 mm, two tolerances: 0.70.0 cut them, and a
/// vertex put on the rim's seam, that far from the wall's edge, gets them refused, so the cut is
/// done once more with such vertices beside the seam. 0.70.0 refused the others, whose vertices do belong on the seam: they are nearer it, but for one in the
/// last case, 2.3e-5 mm off.
///
/// Half of the disc's sweep lies in the wall it lies on, and the ring sector sees it pass once,
/// so the cut takes π r² × pitch × angle / 360 / 2. The walls of both coils lie within a
/// ten-thousandth of the pitch of the true screw surfaces, which moves that by at most as much
/// over the area of the disc's path through the sector, for each coil.
///
/// Built as the app builds a design, with "Certify geometry" off. Certified, the last two are
/// refused.
#[test]
fn a_disc_coiled_along_a_groove_a_hair_wider_cuts_half_its_sweep() {
    solidcraft_kernel::rigor::following_designs(discs_cut_half_their_sweep);
}

fn discs_cut_half_their_sweep() {
    // mid radius, half width and half height of the groove, pitch, turns, sector in degrees,
    // disc radius less half width, height of the disc over the groove's middle
    let cases = [
        (9.49, 0.96, 0.59, 0.713, 0.729, 60.0, -2e-5, 0.59),
        (7.83, 1.13, 0.59, 0.775, 0.675, 40.0, -2e-5, -0.59),
        (9.87, 1.26, 0.46, 1.9, 1.24, 40.0, -2e-5, -0.46),
        (11.55, 1.3, 0.48, 2.583, 1.107, 60.0, -0.001, 0.48),
        (9.79, 1.25, 0.49, 2.464, 1.051, 60.0, -1e-5, 0.49),
        (11.86, 1.36, 0.48, 2.127, 1.402, 60.0, -1.331_564_942_528_330_2e-5, 0.48),
    ];
    let mut failures = Vec::new();
    for case in cases {
        let (mid, half, _, pitch, _, sector, hair, _) = case;
        let r = half + hair;
        let want = PI * r * r * pitch * sector / 360.0 / 2.0;
        let bound = 2.0 * (pitch * 1e-4) * 2.0 * r * mid * sector.to_radians();
        match disc_takes(case) {
            Err(e) => failures.push(format!("{mid}: {e}")),
            Ok(took) if (took - want).abs() > bound => failures.push(format!("{mid}: took {took} mm³, not {want} within {bound}")),
            Ok(_) => {}
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// #38396: done once more with the vertices beside the seam, the first cut gives the part back
/// whole, as 0.70.0 did. In the second the disc's body carries a flat ring that slices the top off
/// the sector: the slice comes out right, 18.8586 mm³, and all that the disc should take is left.
/// Neither is an answer, so they are refused, or right. In the third the disc's path ends inside
/// the sector, and it takes less than half its sweep.
///
/// What each should take is counted along the screw, over cells of the disc's path through the
/// sector less the groove, plus the slice, 0.4 mm times the sector's area. The bound is that of
/// [`a_disc_coiled_along_a_groove_a_hair_wider_cuts_half_its_sweep`], at most 0.01 mm³ here.
#[test]
fn a_cut_that_loses_where_the_bodies_cross_is_refused() {
    solidcraft_kernel::rigor::following_designs(|| {
        let cases = [
            ((9.15, 1.53, 0.49, 0.85, 0.781, 120.0, 2e-5, 0.49), false, 0.735),
            ((9.62, 1.34, 0.4, 1.495, 1.153, 60.0, -4.683_492_394_116_311e-6, -0.4), true, 19.5614),
            ((8.54, 0.93, 0.52, 1.229, 0.581, 120.0, -1e-5, -0.52), false, 0.2070),
        ];
        for (case, ring, want) in cases {
            let took = disc_and_ring_take(case, ring);
            assert!(took.as_ref().map_or(true, |took| (took - want).abs() < 0.01), "{case:?}: {took:?}, not {want}");
        }
    });
}

type Case = (f64, f64, f64, f64, f64, f64, f64, f64);

/// What the disc's sweep takes from the grooved ring sector (mm³), or why the cut is refused. The
/// case as [`discs_cut_half_their_sweep`] lists it.
fn disc_takes(case: Case) -> Result<f64, String> {
    disc_and_ring_take(case, false)
}

/// [`disc_takes`], with the disc's body joined first to a `ring` that takes the top 0.4 mm off the
/// sector, and to a post in the disc's way that carries it.
fn disc_and_ring_take((mid, half, tall, pitch, turns, sector, hair, at): Case, ring: bool) -> Result<f64, String> {
    let r: f64 = half + hair;
    let start = -PI * turns;
    let lift = pitch * start / TAU;
    let (sin, cos) = (start.det_sin(), start.det_cos());
    let top = pitch * turns / 2.0 + tall + 1.0 + pitch;
    let s = &mut crate::session();
    let sketch = |s: &mut Session, name: &str, z: f64, x: [f64; 3], y: [f64; 3], shape: &str, p: Value| {
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": x, "y_dir": y}, "name": name}));
        run(s, shape, p);
        run(s, "sketch.finish", json!({}));
    };
    let up = [0.0, 0.0, 1.0];
    let coil = |s: &mut Session, sketch: &str, body: &str| {
        run(s, "solid.coil", json!({"sketch": sketch, "base": [0, 0, 0], "axis": "z", "pitch": pitch, "turns": turns, "body_name": body}));
    };
    let (left, right) = (mid - half, mid + half);
    let block = json!({"p0": [left - 1.0, -top], "p1": [right + 1.0, top]});
    sketch(s, "Block", 0.0, [1.0, 0.0, 0.0], up, "sketch.rectangle.two_point", block);
    run(
        s,
        "solid.revolve",
        json!({"sketch": "Block", "axis": {"origin": [0, 0, 0], "dir": up}, "angle": sector, "operation": "new", "body_name": "A"}),
    );
    run(s, "solid.move", json!({"bodies": ["A"], "axis": up, "angle": format!("{} deg", -sector / 2.0)}));
    let groove = json!({"p0": [left, -tall], "p1": [right, tall]});
    sketch(s, "Groove", lift, [cos, sin, 0.0], up, "sketch.rectangle.two_point", groove);
    coil(s, "Groove", "G");
    run(s, "solid.combine", json!({"target": "A", "tools": ["G"], "operation": "cut"}));
    let before = volume(s);
    let disc = json!({"center": [mid, 0], "radius": r});
    sketch(s, "Disc", at + lift, [cos, sin, 0.0], [-sin, cos, 0.0], "sketch.circle.center", disc);
    coil(s, "Disc", "B");
    if ring {
        let over = json!({"p0": [left - 1.5, top - 0.4], "p1": [right + 1.5, top + 1.0]});
        sketch(s, "Ring", 0.0, [1.0, 0.0, 0.0], up, "sketch.rectangle.two_point", over);
        run(
            s,
            "solid.revolve",
            json!({"sketch": "Ring", "axis": {"origin": [0, 0, 0], "dir": up}, "angle": 360, "operation": "new", "body_name": "T"}),
        );
        run(
            s,
            "solid.box",
            json!({"corner": [-mid - 0.4, -0.5, -top - 0.5], "length": 0.8, "width": 1, "height": 2.0 * top + 1.0, "operation": "join", "targets": ["T"]}),
        );
        run(s, "solid.combine", json!({"target": "B", "tools": ["T"], "operation": "join"}));
    }
    s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "cut"})).map_err(|e| e.to_string())?;
    Ok(before - volume(s))
}
