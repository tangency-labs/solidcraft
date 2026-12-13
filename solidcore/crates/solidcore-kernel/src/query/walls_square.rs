//! Whether the faces beside a planar face are straight walls square to it: planes square to it,
//! cylinders whose axis runs along its normal, and B-spline surfaces that are a straight
//! extrusion along its normal. Those are the walls a loft end square to the face meets with G1,
//! G2 and G3 exactly, since the end's prism is the wall itself (the end conditions of
//! `sweep::skin_ends`).
//!
//! Upstream: none (not in SMLib).
//!
//! A loft end can also follow walls drafted at one angle ([`walls_draft`]): planes leaning by
//! it from square, and cones about axes along the face's normal of that half angle, the
//! drafted extrusion of the face's outline that `sweep::skin_ends::SkinEnd::Drafted` leaves
//! along.
//!
//! | Rust                                  | Upstream |
//! |---------------------------------------|----------|
//! | [`walls_square`]                      | (none)   |
//! | [`walls_draft`], [`WallAt`], [`Draft`] | (none)   |
//!
//! Deviations: no upstream counterpart.

use crate::math::det;

/// A face's surface as a record holds it, for [`walls_square`].
#[derive(Clone, Debug, PartialEq)]
pub enum Wall {
    /// The plane through `origin` along `u` and `v`.
    Plane {
        /// Its first axis.
        u: [f64; 3],
        /// Its second axis.
        v: [f64; 3],
    },
    /// The plane through `origin`, `u_point` and `v_point`.
    PlaneThrough {
        /// A point of it.
        origin: [f64; 3],
        /// The end of its first axis.
        u_point: [f64; 3],
        /// The end of its second axis.
        v_point: [f64; 3],
    },
    /// A cylinder of the frame `x`, `y` (its axis along `x` × `y`).
    Cylinder {
        /// The frame's x axis.
        x: [f64; 3],
        /// The frame's y axis.
        y: [f64; 3],
    },
    /// A cone of the frame `x`, `y` (its axis along `x` × `y`).
    Cone {
        /// The frame's x axis.
        x: [f64; 3],
        /// The frame's y axis.
        y: [f64; 3],
    },
    /// A B-spline surface's net, homogeneous `[x w, y w, z w, w]`, rows along u.
    Net(Vec<Vec<[f64; 4]>>),
    /// Any other surface.
    Other,
}

/// The sine of the largest angle a wall may be off square and still count as square.
const SQUARE_SINE: f64 = 1e-9;

/// Whether every wall in `beside` is a straight wall square to the planar `face`: a plane square
/// to it, a cylinder along its normal, or a net each of whose rows (along u, or along v) is its
/// first row moved by one vector along the normal, at the same weights (to `1e-9` of the net's
/// size). Directions count as square or along within a sine of `1e-9`. `None` when `face` is not
/// a plane or its axes are parallel.
#[must_use]
pub fn walls_square(face: &Wall, beside: &[Wall]) -> Option<bool> {
    let n = unit(plane_normal(face)?)?;
    Some(beside.iter().all(|w| along(w, n)))
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length(a: [f64; 3]) -> f64 {
    det::sqrt(dot(a, a))
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = length(a);
    (l > 0.0 && l.is_finite()).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

fn plane_normal(w: &Wall) -> Option<[f64; 3]> {
    match w {
        Wall::Plane { u, v } => Some(cross(*u, *v)),
        Wall::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => Some(cross(sub(*u_point, *origin), sub(*v_point, *origin))),
        _ => None,
    }
}

/// Whether `w` is a straight wall along the unit direction `n`.
fn along(w: &Wall, n: [f64; 3]) -> bool {
    match w {
        Wall::Plane { .. } | Wall::PlaneThrough { .. } => plane_normal(w)
            .and_then(unit)
            .is_some_and(|m| dot(m, n).abs() <= SQUARE_SINE),
        Wall::Cylinder { x, y } => {
            unit(cross(*x, *y)).is_some_and(|z| length(cross(z, n)) <= SQUARE_SINE)
        }
        Wall::Net(net) => extruded_along(net, n),
        Wall::Cone { .. } | Wall::Other => false,
    }
}

/// A wall beside a planar face where they meet: its surface, and the outward normals of the
/// wall and of the face at one point of an edge they share.
#[derive(Clone, Debug, PartialEq)]
pub struct WallAt {
    /// The wall's surface.
    pub wall: Wall,
    /// The wall's normal out of the material there.
    pub normal: [f64; 3],
    /// The face's normal out of the material there.
    pub face_normal: [f64; 3],
}

/// How a loft end on a planar face follows the walls beside it ([`walls_draft`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Draft {
    /// Along walls drafted by this angle (radians, 0 for square walls): leaning outward from
    /// the face (positive) or in over it (negative) on the way out of the material, past the
    /// face. A loft end leaving the face along the drafted extrusion of its outline at that
    /// angle meets them with G1, G2 and G3 exactly.
    Along(f64),
    /// Some wall is neither a straight wall square to the face nor drafted at one angle with
    /// the rest: no loft end follows them exactly.
    Other,
}

/// The largest draft [`walls_draft`] finds: 85 degrees, in radians (a wall leaning further
/// nearly lies in the face).
pub const MOST_DRAFT: f64 = 85.0 * std::f64::consts::PI / 180.0;

/// The draft of the walls beside the planar `face`, each where it meets the face
/// ([`WallAt`]): [`Draft::Along`] when every wall is a straight wall square to it (as
/// [`walls_square`], at 0), or every one is a plane or a cone whose axis runs along the face's
/// normal, all leaning by one angle (within `1e-9` radians, and at most [`MOST_DRAFT`]); a
/// wall's lean is read off its outward normal `ν` against the face's `n`: `sin a = -ν·n`.
/// [`Draft::Other`] otherwise, or where a normal has no length or the face's does not run along
/// its plane's. `None` when `face` is not a plane or its axes are parallel.
#[must_use]
pub fn walls_draft(face: &Wall, beside: &[WallAt]) -> Option<Draft> {
    let axis = unit(plane_normal(face)?)?;
    let mut found: Option<f64> = None;
    for at in beside {
        let (Some(n), Some(nu)) = (unit(at.face_normal), unit(at.normal)) else {
            return Some(Draft::Other);
        };
        if length(cross(n, axis)) > SQUARE_SINE {
            return Some(Draft::Other);
        }
        let rise = dot(nu, n);
        let across = length(sub(nu, [n[0] * rise, n[1] * rise, n[2] * rise]));
        let lean = det::atan2(-rise, across);
        let a = match &at.wall {
            Wall::Plane { .. } | Wall::PlaneThrough { .. } => lean,
            Wall::Cone { x, y } => {
                if !unit(cross(*x, *y)).is_some_and(|z| length(cross(z, n)) <= SQUARE_SINE) {
                    return Some(Draft::Other);
                }
                lean
            }
            w @ (Wall::Cylinder { .. } | Wall::Net(_)) => {
                if !along(w, n) {
                    return Some(Draft::Other);
                }
                0.0
            }
            Wall::Other => return Some(Draft::Other),
        };
        if a.is_nan() || a.abs() > MOST_DRAFT {
            return Some(Draft::Other);
        }
        match found {
            None => found = Some(a),
            Some(b) if (a - b).abs() <= 1e-9 => {}
            Some(_) => return Some(Draft::Other),
        }
    }
    Some(Draft::Along(found.unwrap_or(0.0)))
}

/// Whether `net` is a straight extrusion along `n`, along u or along v.
fn extruded_along(net: &[Vec<[f64; 4]>], n: [f64; 3]) -> bool {
    let columns = net.first().map_or(0, Vec::len);
    if net.len() < 2 || columns < 2 || net.iter().any(|row| row.len() != columns) {
        return false;
    }
    let flipped: Vec<Vec<[f64; 4]>> = (0..columns)
        .map(|j| net.iter().filter_map(|row| row.get(j).copied()).collect())
        .collect();
    rows_moved_along(net, n) || rows_moved_along(&flipped, n)
}

/// Whether every row of `net` is its first row moved by one vector along `n`, at the same weights.
fn rows_moved_along(net: &[Vec<[f64; 4]>], n: [f64; 3]) -> bool {
    let point = |h: &[f64; 4]| {
        (h[3] > 0.0 && h[3].is_finite()).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
    };
    let Some(first) = net.first() else {
        return false;
    };
    let Some(base) = first.iter().map(point).collect::<Option<Vec<[f64; 3]>>>() else {
        return false;
    };
    let size = base
        .iter()
        .map(|p| p[0].abs().max(p[1].abs()).max(p[2].abs()))
        .fold(1.0_f64, f64::max);
    let tol = 1e-9 * size;
    net.iter().skip(1).all(|row| {
        let Some(moved) = row.iter().map(point).collect::<Option<Vec<[f64; 3]>>>() else {
            return false;
        };
        let same_weights = row
            .iter()
            .zip(first)
            .all(|(a, b)| (a[3] - b[3]).abs() <= 1e-12 * b[3].abs().max(1.0));
        let Some(d) = moved.first().zip(base.first()).map(|(a, b)| sub(*a, *b)) else {
            return false;
        };
        same_weights
            && length(cross(d, n)) <= tol
            && moved
                .iter()
                .zip(&base)
                .all(|(a, b)| length(sub(sub(*a, *b), d)) <= tol)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: [f64; 3] = [0.0, 0.0, 1.0];
    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Y: [f64; 3] = [0.0, 1.0, 0.0];

    #[test]
    fn square_walls_and_the_rest() {
        let top = Wall::Plane { u: X, v: Y };
        let side = Wall::Plane { u: X, v: Z };
        let tilted = Wall::Plane {
            u: X,
            v: [0.0, 0.1, 1.0],
        };
        let upright = Wall::Cylinder { x: X, y: Y };
        let lying = Wall::Cylinder { x: Y, y: Z };
        // A quadratic curve in z = 0 moved up by 3 and by 7: an extrusion along z, given either
        // way round, rational (weights 1, 0.5, 1).
        let row = |z: f64| {
            vec![
                [0.0, 0.0, z, 1.0],
                [1.0, 0.5, 0.5 * z, 0.5],
                [2.0, 0.0, z, 1.0],
            ]
        };
        let extruded = Wall::Net(vec![row(0.0), row(3.0), row(7.0)]);
        let columns = (0..3)
            .map(|j| [row(0.0)[j], row(3.0)[j]].to_vec())
            .collect();
        let extruded_v = Wall::Net(columns);
        // The second row also leans over in x: not along z.
        let leaning = Wall::Net(vec![
            row(0.0),
            vec![
                [0.5, 0.0, 3.0, 1.0],
                [1.5, 0.5, 1.5, 0.5],
                [2.5, 0.0, 3.0, 1.0],
            ],
        ]);
        let square = [side.clone(), upright, extruded, extruded_v];
        assert_eq!(walls_square(&top, &square), Some(true));
        for other in [tilted, lying, leaning, Wall::Other] {
            let mut walls = square.to_vec();
            walls.push(other.clone());
            assert_eq!(walls_square(&top, &walls), Some(false), "{other:?}");
        }
        assert_eq!(walls_square(&upright_face(), &square), None);
        assert_eq!(walls_square(&Wall::Plane { u: X, v: X }, &square), None);
        let through = Wall::PlaneThrough {
            origin: [1.0, 1.0, 5.0],
            u_point: [2.0, 1.0, 5.0],
            v_point: [1.0, 2.0, 5.0],
        };
        assert_eq!(walls_square(&through, &[side]), Some(true));
    }

    #[test]
    fn walls_drafted_at_one_angle() {
        let top = Wall::Plane { u: X, v: Y };
        let (s, c) = det::sin_cos(5.0_f64.to_radians());
        // A wall leaning in over the face by 5 degrees on the way up: its outward normal
        // tips up. One on the side x = +1 and one on y = -1, and a cone about z.
        let side = |nu: [f64; 3]| WallAt {
            wall: Wall::Plane { u: X, v: Z },
            normal: nu,
            face_normal: Z,
        };
        let east = side([c, 0.0, s]);
        let south = side([0.0, -c, s]);
        let cone = WallAt {
            wall: Wall::Cone { x: X, y: Y },
            normal: [-c * 0.6, c * 0.8, s],
            face_normal: Z,
        };
        let Some(Draft::Along(a)) = walls_draft(&top, &[east.clone(), south.clone(), cone.clone()])
        else {
            panic!("drafted")
        };
        assert!((a + 5.0_f64.to_radians()).abs() < 1e-12, "{a}");
        // Leaning out: the normal tips down.
        let out = side([c, 0.0, -s]);
        assert_eq!(
            walls_draft(&top, std::slice::from_ref(&out)),
            Some(Draft::Along(5.0_f64.to_radians()))
        );
        // Square walls are drafted by 0.
        let upright = WallAt {
            wall: Wall::Cylinder { x: X, y: Y },
            normal: X,
            face_normal: Z,
        };
        assert_eq!(
            walls_draft(&top, &[side(X), upright.clone()]),
            Some(Draft::Along(0.0))
        );
        // Two angles, a cone lying down, a cylinder beside a drafted wall, any other surface,
        // a face normal off the plane's: no one draft.
        let lying = WallAt {
            wall: Wall::Cone { x: Y, y: Z },
            ..cone.clone()
        };
        let other = WallAt {
            wall: Wall::Other,
            ..east.clone()
        };
        let off = WallAt {
            face_normal: [0.0, 0.1, 1.0],
            ..east.clone()
        };
        for walls in [
            vec![east.clone(), out],
            vec![lying],
            vec![east.clone(), upright],
            vec![other],
            vec![off],
        ] {
            assert_eq!(walls_draft(&top, &walls), Some(Draft::Other), "{walls:?}");
        }
        assert_eq!(walls_draft(&upright_face(), &[east]), None);
    }

    fn upright_face() -> Wall {
        Wall::Cylinder { x: X, y: Y }
    }
}
