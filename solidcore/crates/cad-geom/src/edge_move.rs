//! Moving a straight edge between two flat faces: which of the two faces tilt, and by how much.
//!
//! A straight edge is moved parallel to itself by tilting the flat faces at it. A
//! face whose plane the move stays in keeps its place. Any other face turns about its hinge, the
//! straight edge of the same face that is parallel to the moved one and furthest from it: the new
//! plane goes through the hinge and the moved edge, so the axis and the angle follow in closed
//! form. The caller turns the faces one after the other; each keeps its hinge, so the two new
//! planes meet in the moved edge whichever goes first.
//!
//! Every input is checked; nothing here panics. A move that only slides the edge along itself, a
//! face without a parallel edge to turn about, and a move that would turn a face a quarter turn or
//! more (it has then passed the hinge) are refused with the reason ([`Refusal`]).

use crate::det;
use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// How far from parallel two unit directions may be to count as parallel (the sine).
const PARALLEL: f64 = 1e-9;
/// A distance below this share of the lengths at hand is none.
const NONE: f64 = 1e-12;
/// Where between the hinge and the moved edge [`Tilt::on_face`] lies: close to the hinge, whose
/// place no tilt changes.
const BESIDE_HINGE: f64 = 1e-3;

/// A flat face at the moved edge.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeFace {
    /// The caller's index for the face.
    pub face: usize,
    /// A normal of the face's plane, of any length.
    pub normal: Vec3,
    /// The ends of the face's straight edges. The moved edge may be among them.
    pub lines: Vec<[Vec3; 2]>,
}

/// How one face turns ([`plan`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tilt {
    /// The caller's index for the face.
    pub face: usize,
    /// A point of the hinge, the middle of the edge the face turns about.
    pub hinge: Vec3,
    /// The unit axis through [`Tilt::hinge`].
    pub axis: Vec3,
    /// The turn about the axis in radians, by the right-hand rule: more than 0, less than a
    /// quarter turn.
    pub angle: f64,
    /// A point on the face beside the hinge, to find the face by after the other one has turned.
    pub on_face: Vec3,
}

/// Why an edge is not moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// The edge has no length, or a number is not finite.
    BadInput,
    /// The move is nothing, or only slides the edge along itself.
    AlongItself,
    /// The face (the caller's index) has no other edge parallel to the moved one.
    NoHinge {
        /// The caller's index for the face.
        face: usize,
    },
    /// The move takes the edge to its face's hinge or past it.
    PastHinge {
        /// The caller's index for the face.
        face: usize,
        /// A point of the hinge.
        hinge: Vec3,
    },
}

/// The tilts that move the straight edge `edge` between the flat faces `faces` by `by`: none for
/// a face whose plane the move stays in, one for any other.
///
/// # Errors
/// The [`Refusal`] of the edge, the move or the first face that cannot follow it.
pub fn plan(edge: [Vec3; 2], faces: &[EdgeFace; 2], by: Vec3) -> Result<Vec<Tilt>, Refusal> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let [a, b] = edge;
    let along = b - a;
    let length = along.length();
    if !(finite(a) && finite(b) && finite(by) && length > 0.0) {
        return Err(Refusal::BadInput);
    }
    let dir = along * (1.0 / length);
    let across = by - dir * by.dot(dir);
    let size = length.max(by.length());
    if across.length() <= NONE * size {
        return Err(Refusal::AlongItself);
    }
    let mut tilts = Vec::new();
    for f in faces {
        let normal = f.normal.length();
        if !(finite(f.normal) && normal > 0.0) {
            return Err(Refusal::BadInput);
        }
        if (across.dot(f.normal) / normal).abs() <= NONE * size {
            continue;
        }
        let (hinge, arm) = hinge(a, dir, f).ok_or(Refusal::NoHinge { face: f.face })?;
        // The arm from the hinge to the edge, before and after: both square to the edge.
        let moved = arm + across;
        let (turn, ahead) = (dir.dot(arm.cross(moved)), arm.dot(moved));
        if ahead <= NONE * arm.dot(arm) {
            return Err(Refusal::PastHinge {
                face: f.face,
                hinge,
            });
        }
        let angle = det::atan2(turn, ahead);
        let axis = if angle < 0.0 { dir * -1.0 } else { dir };
        tilts.push(Tilt {
            face: f.face,
            hinge,
            axis,
            angle: angle.abs(),
            on_face: hinge + arm * BESIDE_HINGE,
        });
    }
    Ok(tilts)
}

/// The middle of the straight edge of `f` that is parallel to `dir` and furthest from the line
/// through `at` along it, and the arm from it square to `dir` onto that line. `None` where every
/// parallel edge lies on that line.
fn hinge(at: Vec3, dir: Vec3, f: &EdgeFace) -> Option<(Vec3, Vec3)> {
    let mut best: Option<(Vec3, Vec3, f64)> = None;
    for [p, q] in &f.lines {
        let along = *q - *p;
        let length = along.length();
        if !(length > 0.0 && along.cross(dir).length() <= PARALLEL * length) {
            continue;
        }
        let middle = (*p + *q) * 0.5;
        let to = at - middle;
        let arm = to - dir * to.dot(dir);
        let far = arm.length();
        if far > PARALLEL * length && best.is_none_or(|(_, _, b)| far > b) {
            best = Some((middle, arm, far));
        }
    }
    best.map(|(middle, arm, _)| (middle, arm))
}

/// Worked out by hand on a 40 x 24 x 10 box (#15551): which faces turn, about which edge, by
/// which angle, and every refusal.
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        (a.x - b.x).abs() < 1e-12 && (a.y - b.y).abs() < 1e-12 && (a.z - b.z).abs() < 1e-12
    }

    fn loop_of(p: [Vec3; 4]) -> Vec<[Vec3; 2]> {
        (0..4).map(|i| [p[i], p[(i + 1) % 4]]).collect()
    }

    /// The box's upper edge at x = 40, its top (face 7) and its side (face 9).
    fn box_edge() -> ([Vec3; 2], [EdgeFace; 2]) {
        let [a, b] = [v(40.0, 0.0, 10.0), v(40.0, 24.0, 10.0)];
        let top = EdgeFace {
            face: 7,
            normal: v(0.0, 0.0, 1.0),
            lines: loop_of([v(0.0, 0.0, 10.0), a, b, v(0.0, 24.0, 10.0)]),
        };
        let side = EdgeFace {
            face: 9,
            normal: v(3.0, 0.0, 0.0),
            lines: loop_of([v(40.0, 0.0, 0.0), v(40.0, 24.0, 0.0), b, a]),
        };
        ([a, b], [top, side])
    }

    /// Where `t` takes `p`: turned about its axis through its hinge.
    fn turned(t: &Tilt, p: Vec3) -> Vec3 {
        let (s, c) = det::sin_cos(t.angle);
        let r = p - t.hinge;
        t.hinge + r * c + t.axis.cross(r) * s + t.axis * (t.axis.dot(r) * (1.0 - c))
    }

    #[test]
    fn an_edge_moved_in_one_face_tilts_only_the_other() {
        let (edge, faces) = box_edge();
        // Up 4 mm: the top turns about its far edge, by the angle whose tangent is 4 / 40.
        let up = plan(edge, &faces, v(0.0, 0.0, 4.0)).unwrap();
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].face, 7);
        assert!(near(up[0].hinge, v(0.0, 12.0, 10.0)), "{up:?}");
        assert!((up[0].angle - det::atan2(4.0, 40.0)).abs() < 1e-15);
        assert!(turned(&up[0], v(20.0, 12.0, 10.0)).z > 10.0);
        // Out 5 mm: the side turns about its lower edge, by the angle whose tangent is 5 / 10.
        let out = plan(edge, &faces, v(5.0, 0.0, 0.0)).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].face, 9);
        assert!(near(out[0].hinge, v(40.0, 12.0, 0.0)), "{out:?}");
        assert!((out[0].angle - det::atan2(5.0, 10.0)).abs() < 1e-15);
        assert!(turned(&out[0], v(40.0, 12.0, 5.0)).x > 40.0);
    }

    /// Moved out 5 and up 4 mm both faces tilt, and each new plane holds the whole moved edge. The
    /// part of the move along the edge changes nothing.
    #[test]
    fn an_edge_moved_out_of_both_faces_lies_in_both_new_planes() {
        let (edge, faces) = box_edge();
        for along in [0.0, 3.0] {
            let tilts = plan(edge, &faces, v(5.0, along, 4.0)).unwrap();
            assert_eq!(tilts.iter().map(|t| t.face).collect::<Vec<_>>(), [7, 9]);
            for (t, f) in tilts.iter().zip(&faces) {
                let normal = turned(t, t.hinge + f.normal) - t.hinge;
                for p in edge {
                    let off = (p + v(5.0, 0.0, 4.0) - t.hinge).dot(normal);
                    assert!(off.abs() < 1e-12, "{t:?} is {off} off");
                }
                // The point to find the face by lies on it.
                assert!((t.on_face - t.hinge).dot(f.normal).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn a_move_no_tilt_makes_is_refused() {
        let (edge, faces) = box_edge();
        assert_eq!(
            plan(edge, &faces, v(0.0, 6.0, 0.0)),
            Err(Refusal::AlongItself)
        );
        assert_eq!(plan(edge, &faces, Vec3::ZERO), Err(Refusal::AlongItself));
        assert_eq!(
            plan(edge, &faces, v(f64::NAN, 0.0, 1.0)),
            Err(Refusal::BadInput)
        );
        assert_eq!(
            plan([edge[0]; 2], &faces, v(0.0, 0.0, 1.0)),
            Err(Refusal::BadInput)
        );
        // A top that is a triangle has no edge parallel to this one.
        let mut triangle = faces.clone();
        triangle[0].lines = vec![
            edge,
            [edge[1], v(0.0, 12.0, 10.0)],
            [v(0.0, 12.0, 10.0), edge[0]],
        ];
        assert_eq!(
            plan(edge, &triangle, v(0.0, 0.0, 4.0)),
            Err(Refusal::NoHinge { face: 7 })
        );
        // 40 mm in and up 1: the edge would stand over the top's hinge.
        let past = plan(edge, &faces, v(-40.0, 0.0, 1.0));
        assert!(
            matches!(past, Err(Refusal::PastHinge { face: 7, .. })),
            "{past:?}"
        );
    }
}
