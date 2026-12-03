//! A face's control net, read for a client to show ([`ControlNets::face_net`]): the control points
//! of the B-spline surface a face lies on, their weights, the knots and degrees that place the
//! surface on them, which points are one point (a closed surface's seam, a pole), whether the face
//! is trimmed on its surface, and whether an edit of the net would take it. General to any kernel
//! that holds B-spline surfaces; what is drawn of it is the application's.
//!
//! The net is `count[0]` points along u by `count[1]` along v. `points[i * count[1] + j]` is the
//! point of the i-th u index and the j-th v index: row `i` holds the points of u index `i`.

use crate::Backend;

/// The most control points [`ControlNets::face_net`] reads of one face: a net larger than this is
/// refused ([`NetRefused::TooLarge`]) rather than sent to a client to draw.
pub const MAX_NET_POINTS: usize = 1 << 16;

/// The control net of the B-spline surface a face lies on ([`ControlNets::face_net`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceNet {
    /// Whether the surface is rational: then `weights` holds each point's weight.
    pub rational: bool,
    /// Whether the face is less than its surface's whole natural box. The net is the whole
    /// surface's all the same.
    pub trimmed: bool,
    /// Whether the face's normal in its shell is its surface's natural normal (`∂S/∂u × ∂S/∂v`);
    /// `None` for a face no shell uses.
    pub same_sense: Option<bool>,
    /// The degrees along u and v.
    pub degree: [usize; 2],
    /// The number of control points along u and v.
    pub count: [usize; 2],
    /// The knot vectors along u and v, each `count + degree + 1` long.
    pub knots: [Vec<f64>; 2],
    /// Whether each knot vector is clamped (its first and last `degree + 1` knots each one value).
    pub clamped: [bool; 2],
    /// Whether each knot vector is periodic (unclamped, its knots one period apart at both ends).
    pub periodic: [bool; 2],
    /// The surface's natural parameter box, `[[u0, u1], [v0, v1]]`.
    pub domain: [[f64; 2]; 2],
    /// The control points, Euclidean, row by row (u index major), in the body's frame.
    pub points: Vec<[f64; 3]>,
    /// Each point's weight, in the order of `points`, for a rational surface; `None` otherwise.
    pub weights: Option<Vec<f64>>,
    /// The groups of points that are one point, each `[u index, v index]`: a closed surface's
    /// seam twins, a pole's row. A point in no group stands alone.
    pub ties: Vec<Vec<[usize; 2]>>,
    /// `Ok` when a control-net edit takes this face as it is; else why it does not
    /// ([`NetRefused::Trimmed`], [`NetRefused::Periodic`], [`NetRefused::Unclamped`]).
    pub editable: Result<(), NetRefused>,
}

impl FaceNet {
    /// The point of u index `i` and v index `j`; `None` past the net.
    pub fn point(&self, i: usize, j: usize) -> Option<[f64; 3]> {
        let [rows, cols] = self.count;
        if i >= rows || j >= cols {
            return None;
        }
        i.checked_mul(cols).and_then(|row| row.checked_add(j)).and_then(|n| self.points.get(n)).copied()
    }
}

/// Why a kernel does not read a face's control net, or why an edit of it would not take the face
/// ([`FaceNet::editable`]).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NetRefused {
    /// The body has no face of that index.
    #[error("the body has no face {face} (it has {faces})")]
    NoFace {
        /// The face asked for.
        face: usize,
        /// How many faces the body has.
        faces: usize,
    },
    /// The face is not on a B-spline surface of its own: a plane, an analytic surface, a blend or
    /// a sweep by its definition. `kind` names the surface (`plane`, `cylinder`, `blend`, ...).
    #[error("the face is a {kind} surface, not a B-spline surface, so it has no control net")]
    NotSpline {
        /// The kind of surface the face is on.
        kind: &'static str,
    },
    /// The face is trimmed on its surface: its net reads, but an edit of it takes untrimmed faces
    /// only.
    #[error("the face is trimmed on its surface")]
    Trimmed,
    /// The surface's knots are periodic (unclamped, wrapping round): its net reads, but an edit of
    /// it takes clamped nets only.
    #[error("the surface's knots are periodic")]
    Periodic,
    /// The surface's knots are not clamped at both ends, so the net's outer lines are not the
    /// surface's boundary curves: its net reads, but an edit of it takes clamped nets only.
    #[error("the surface's knots are not clamped")]
    Unclamped,
    /// The net has more control points than a client is sent.
    #[error("the control net has {count} control points, more than the {max} shown")]
    TooLarge {
        /// The net's control points.
        count: usize,
        /// The most that are read.
        max: usize,
    },
    /// The body has no exact faces (a mesh body).
    #[error("the body has no exact faces")]
    NoRecord,
    /// The surface's knots or points are not a surface the kernel reads.
    #[error("the face's surface could not be read")]
    Unreadable,
}

impl NetRefused {
    /// The refusal's stable code, for a reply a client reads (`not_spline`, `trimmed`, ...).
    pub const fn code(&self) -> &'static str {
        match self {
            NetRefused::NoFace { .. } => "no_face",
            NetRefused::NotSpline { .. } => "not_spline",
            NetRefused::Trimmed => "trimmed",
            NetRefused::Periodic => "periodic",
            NetRefused::Unclamped => "unclamped",
            NetRefused::TooLarge { .. } => "too_large",
            NetRefused::NoRecord => "no_record",
            NetRefused::Unreadable => "unreadable",
        }
    }
}

/// A kernel's control nets ([`crate::OpKind::ControlNets`]).
pub trait ControlNets: Backend {
    /// The control net of the B-spline surface face `face` of `body` lies on (its index in the
    /// body's record), at most `max_points` points.
    ///
    /// # Errors
    /// [`NetRefused`]: no such face, a face not on a B-spline surface of its own, a net of more
    /// than `max_points` points, a body with no exact faces, a surface the kernel does not read.
    fn face_net(&self, body: &Self::Form, face: usize, max_points: usize) -> Result<FaceNet, NetRefused>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_is_found_by_its_u_and_v_index_and_none_past_the_net() {
        let net = FaceNet {
            rational: false,
            trimmed: false,
            same_sense: Some(true),
            degree: [1, 1],
            count: [2, 3],
            knots: [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 0.5, 1.0, 1.0]],
            clamped: [true, true],
            periodic: [false, false],
            domain: [[0.0, 1.0], [0.0, 1.0]],
            points: (0..6).map(|n| [f64::from(n), 0.0, 0.0]).collect(),
            weights: None,
            ties: Vec::new(),
            editable: Ok(()),
        };
        assert_eq!(net.point(1, 2), Some([5.0, 0.0, 0.0]), "row 1 holds u index 1");
        assert_eq!(net.point(0, 1), Some([1.0, 0.0, 0.0]));
        assert_eq!(net.point(2, 0), None);
        assert_eq!(net.point(0, 3), None);
        assert_eq!(net.point(usize::MAX, usize::MAX), None);
    }

    #[test]
    fn refusals_have_their_own_codes_and_say_control_net() {
        let all = [
            NetRefused::NoFace { face: 3, faces: 2 },
            NetRefused::NotSpline { kind: "plane" },
            NetRefused::Trimmed,
            NetRefused::Periodic,
            NetRefused::Unclamped,
            NetRefused::TooLarge { count: 10, max: 5 },
            NetRefused::NoRecord,
            NetRefused::Unreadable,
        ];
        let mut codes: Vec<&str> = all.iter().map(NetRefused::code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        assert!(NetRefused::NotSpline { kind: "plane" }.to_string().contains("control net"));
        assert!(all.iter().all(|r| !r.to_string().contains("pole")), "the glossary's words");
    }
}
