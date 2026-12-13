//! Issue #29879: a revolve that leaves a hole about a ten-thousandth of a millimetre in radius,
//! far from the origin.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::TAU;

use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

use crate::{measure, revolve, validation::check_kept};

/// The hole's rim is a whole circle. Far from the origin its radius is so small that the
/// rounding of a coordinate is a ten-thousandth of a degree or so of it, and the circle took an
/// end angle that much short of 360 degrees: SMLib's check then refused the body ("Bad Loop
/// Orient"). Each row is a place, the direction the profile's height runs in, and the hole's
/// radius; the volume is by Pappus, the profile's area times its centroid's path.
#[test]
fn a_hole_a_ten_thousandth_wide_revolved_far_from_the_origin_passes_the_check() {
    let far = Vec3::new(100_000.0, -200_000.0, 50_000.0);
    let (down, along) = ((Vec3::X, Vec3::new(0.0, 0.0, -1.0)), (Vec3::Y, Vec3::X));
    let rows = [
        (Vec3::ZERO, down, 0.0001),
        (Vec3::new(12_345.6, -789.0, 4_321.0), down, 0.0001),
        (Vec3::new(50_000.0, 50_000.0, 0.0), down, 0.000_12),
        (Vec3::new(50_000.0, 50_000.0, 0.0), along, 0.000_12),
        // the issue's own part, as the triangle
        (far, down, 0.0001),
        (far, along, 0.0003),
        (Vec3::new(-200_000.0, 100_000.0, 7.0), down, 0.0001),
        (Vec3::new(-200_000.0, 100_000.0, 7.0), along, 0.000_15),
        // the issue's same part one step along
        (far, down, 0.001),
        // a hole wide enough to have been built before
        (far, down, 0.01),
    ];
    // (points from the hole's wall, area, centroid's distance from the wall)
    let triangle = ([Vec2::ZERO, Vec2::new(15.0, 0.0), Vec2::new(0.0, -20.0)].to_vec(), 150.0, 5.0);
    let rectangle = ([Vec2::ZERO, Vec2::new(6.0, 0.0), Vec2::new(6.0, -9.0), Vec2::new(0.0, -9.0)].to_vec(), 54.0, 3.0);
    let mut bad = Vec::new();
    for (name, (points, area, centroid)) in [("triangle", &triangle), ("rectangle", &rectangle)] {
        for &(origin, (x, y), radius) in &rows {
            let at = format!("{name}, hole {radius} at {origin:?} along {y:?}");
            let outer = Loop2::polygon(&points.iter().map(|p| Vec2::new(p.x + radius, p.y)).collect::<Vec<_>>());
            let region = Region2 { outer, holes: Vec::new() };
            let bodies = match revolve(&Plane { origin, x, y }, &[region], Vec2::ZERO, Vec2::Y, TAU) {
                Ok(bodies) if bodies.len() == 1 => bodies,
                other => {
                    bad.push(format!("{at}: {:?}", other.map(|b| b.len())));
                    continue;
                }
            };
            if let Err(e) = check_kept(&bodies[0]) {
                bad.push(format!("{at}: {e:?}"));
                continue;
            }
            let (volume, want) = (measure(&bodies[0]).unwrap().volume, TAU * (radius + centroid) * area);
            if (volume - want).abs() > 1e-9 * want {
                bad.push(format!("{at}: volume {volume}, want {want}"));
            }
        }
    }
    assert!(bad.is_empty(), "{} of {}:\n{}", bad.len(), 2 * rows.len(), bad.join("\n"));
}
