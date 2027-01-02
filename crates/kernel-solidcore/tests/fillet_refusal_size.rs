//! #40882: a fillet refused as too large names no size past the one asked.

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{BoolOp, FilletTurn, boolean, cylinder, extrude_planar_regions, fillet_radii, fillet_removing, loft, measure_mass};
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

/// #46312: a disc less a hexagonal hole about its axis, the outer circle and the hole's top edges
/// rounded by a radius too large for the ring. The rounds build up to a limit and not past it, so the
/// radius the refusal names has to build as it reads: 4.834611 was named in the first ring for
/// 4.8346107, and refused when asked. A ring whose refusal names no radius says nothing untrue.
#[test]
fn a_ring_s_rounds_refused_as_too_large_name_a_radius_that_builds_as_it_reads() {
    let mut names = 0;
    // the disc's radius, that of the hole's corners, and the radius asked
    for [outer, corner, asked] in [[26.811, 17.767, 7.5974], [25.812, 21.394, 2.9383], [12.325, 11.259, 0.709]] {
        let height = 3.0 * outer;
        let (half, across) = (corner / 2.0, corner * 0.75_f64.sqrt());
        let hole = [[corner, 0.0], [half, across], [-half, across], [-corner, 0.0], [-half, -across], [half, -across]].map(|[x, y]| Vec2::new(x, y));
        let sides = (0..6).map(|i| Seg2::Line { a: hole[i], b: hole[(i + 1) % 6] }).collect();
        let disc = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), outer, height).unwrap();
        let tool = extrude_planar_regions(&Plane::XY, &[Region2 { outer: Loop2 { segs: sides }, holes: Vec::new() }], -1.0, height + 1.0).unwrap();
        let ring = boolean(&disc, &tool, BoolOp::Cut).unwrap().unwrap();
        let mut edges = vec![Vec3::new(-outer, 0.0, height)];
        edges.extend((0..6).map(|i| {
            let (a, b) = (hole[i], hole[(i + 1) % 6]);
            Vec3::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0, height)
        }));
        let refusal = fillet_removing(&ring, &edges, asked, FilletTurn::Mitre).map(drop).unwrap_err().to_string();
        let named = refusal.split("it builds at a radius of ").nth(1).and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse::<f64>().ok());
        let Some(named) = named else { continue };
        names += 1;
        let (rounded, _) = fillet_removing(&ring, &edges, named, FilletTurn::Mitre).unwrap_or_else(|e| panic!("{outer}, {named}: {e}"));
        let (before, after) = (measure_mass(&ring).unwrap().volume, measure_mass(&rounded).unwrap().volume);
        assert!(after < before && after > 0.9 * before, "{outer}, {named}: {after} of {before}");
    }
    assert!(names > 0, "no refusal names a radius");
}
