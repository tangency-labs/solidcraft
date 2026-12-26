//! How far the straight runs of a sheet panel's outline lie past a bend's tangent (main's
//! `cad_geom::sheet_crossing`; its search for a sheet's crossings of a face is the kernel's here).

use solidcraft_values::Vec2;

use crate::vec::Vec2Geom;

/// How far each end of a straight run lies past a finite bend tangent, measured along
/// the run. `inward` points from the bend's anchor into the panel; the tangent is
/// `setback` inside that anchor. Parallel runs and runs clear of the tangent span
/// have no overrun. This reads analytic lines only, independently of tessellation.
#[must_use]
pub fn bend_end_overruns(run: [Vec2; 2], anchor: Vec2, direction: Vec2, length: f64, inward: f64, setback: f64, tolerance: f64) -> [f64; 2] {
    let [a, b] = run;
    let span = a.dist(b);
    if !span.is_finite() || span <= tolerance {
        return [0.0; 2];
    }
    let normal = Vec2::new(-direction.y, direction.x) * inward;
    let tangent = anchor + normal * setback;
    let one = |p: Vec2, other: Vec2| {
        let depth = -(p - tangent).dot(normal);
        let rate = ((other - p) / span).dot(normal);
        if !depth.is_finite() || depth <= tolerance || rate <= tolerance {
            return 0.0;
        }
        let distance = depth / rate;
        let crossing = p + (other - p) * (distance / span);
        let along = (crossing - tangent).dot(direction);
        if distance <= span + tolerance && along >= -tolerance && along <= length + tolerance { distance } else { 0.0 }
    };
    [one(a, b), one(b, a)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bend_overruns_follow_the_run_and_respect_the_finite_tangent_and_tolerance() {
        let read = |a, b| bend_end_overruns([a, b], Vec2::ZERO, Vec2::new(1.0, 0.0), 40.0, 1.0, 4.0, 1e-6);
        assert_eq!(read(Vec2::ZERO, Vec2::new(0.0, 30.0)), [4.0, 0.0]);
        assert_eq!(read(Vec2::new(0.0, 30.0), Vec2::ZERO), [0.0, 4.0]);
        // A 3-4-5 direction crosses Y=4 after 5 mm along the run.
        assert_eq!(read(Vec2::ZERO, Vec2::new(6.0, 8.0)), [5.0, 0.0]);
        assert_eq!(read(Vec2::new(-1.0, 0.0), Vec2::new(-1.0, 30.0)), [0.0; 2]);
        assert_eq!(read(Vec2::new(0.0, 30.0), Vec2::new(40.0, 30.0)), [0.0; 2]);
        assert_eq!(read(Vec2::new(0.0, 4.0 - 1e-7), Vec2::new(0.0, 30.0)), [0.0; 2]);
    }
}
