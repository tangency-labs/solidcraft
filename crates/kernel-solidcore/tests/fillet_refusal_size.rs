//! #40882: a fillet refused as too large names no size past the one asked.

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::{Loop2, Plane, Seg2, Vec2, Vec3};
use solidcraft_kernel::{fillet_radii, loft};
use std::f64::consts::FRAC_PI_4;

#[test]
fn a_fillet_refused_on_a_square_to_circle_loft_names_no_larger_radius() {
    let corner = [Vec2::new(20.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 20.0), Vec2::new(-10.0, 10.0)];
    let back = corner.map(|p| Vec2::new(-p.x, -p.y));
    let square: Vec<Vec2> = corner.into_iter().chain(back).collect();
    let square = (0..8).map(|i| Seg2::Line { a: square[i], b: square[(i + 1) % 8] }).collect();
    let circle = (0..8).map(|i| Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 16.0, start: f64::from(i) * FRAC_PI_4, sweep: FRAC_PI_4 }).collect();
    let top = Plane { origin: Vec3::new(0.0, 0.0, 25.0), ..Plane::XY };
    let body = loft(&[(Plane::XY, Loop2 { segs: square }), (top, Loop2 { segs: circle })]).unwrap();

    let refusal = fillet_radii(&body, &[(Vec3::new(18.0, 0.0, 12.5), 60.0)]).unwrap_err().to_string();
    let named = refusal.split("that fits is ").nth(1).and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse::<f64>().ok());
    assert!(named.is_none_or(|size| size < 60.0), "{refusal}");
}
