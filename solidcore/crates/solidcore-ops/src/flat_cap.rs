//! The flat cap that closes the loop a lump's deleted faces leave on a plane, from the kernel's
//! [`solidcore::flat_cap`] primitive (which finds the plane and computes every side): the
//! application cuts the slab from the body with a boolean. This module takes the loop's record
//! curves and gives the slab's sides as plain arrays.

use solidcore::flat_cap as k;
use solidcore::Vec3;
use solidcore_record::brep::Curve;

/// The slab a flat cap takes away ([`k::Slab`]): the half-spaces `n · p <= d` whose
/// intersection it is, the first on the loop's plane (its face there is the cap).
#[derive(Clone, Debug, PartialEq)]
pub struct Slab {
    /// The half-spaces, the loop's plane first.
    pub sides: Vec<([f64; 3], f64)>,
}

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn a(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// [`k::slab`]: the slab that cuts off the lump whose deleted faces stand on the closed loop of
/// the record curves `curves` (lines and circles; any other curve gives `None`), `faces` points
/// of each deleted face, `beside` points of each face kept beside the loop, `extent` points the
/// body lies within, `tol` the distance under which a point lies on a plane. `None` when the
/// shape is not that.
#[must_use]
pub fn slab(
    curves: &[Curve],
    faces: &[Vec<[f64; 3]>],
    beside: &[Vec<[f64; 3]>],
    extent: &[[f64; 3]],
    tol: f64,
) -> Option<Slab> {
    let mut loop_curves = Vec::new();
    for c in curves {
        loop_curves.push(match c {
            Curve::Line { start, end } => k::LoopCurve::Line {
                a: v(*start),
                b: v(*end),
            },
            Curve::Circle { frame, radius } => k::LoopCurve::Circle {
                c: v(frame.origin),
                x: v(frame.x_axis),
                y: v(frame.y_axis),
                r: *radius,
            },
            _ => return None,
        });
    }
    let faces: Vec<Vec<Vec3>> = faces
        .iter()
        .map(|f| f.iter().map(|&p| v(p)).collect())
        .collect();
    let beside: Vec<Vec<Vec3>> = beside
        .iter()
        .map(|f| f.iter().map(|&p| v(p)).collect())
        .collect();
    let extent: Vec<Vec3> = extent.iter().map(|&p| v(p)).collect();
    let s = k::slab(&loop_curves, &faces, &beside, &extent, tol)?;
    Some(Slab {
        sides: s.sides.into_iter().map(|(n, d)| (a(n), d)).collect(),
    })
}
