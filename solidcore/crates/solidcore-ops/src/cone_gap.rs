//! [`solidcore::surface::cone_gap`] on plain numbers and record curves.

use solidcore::geom::vector3d::Vec3;
use solidcore::surface::cone_gap as k;
use solidcore_record::brep::{Curve, Curve2};

fn vec(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A cone: its apex, its unit axis (into the cone, away from the apex) and its half angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GapCone {
    /// The apex.
    pub apex: [f64; 3],
    /// The unit axis, pointing into the cone.
    pub axis: [f64; 3],
    /// The half angle, radians.
    pub half: f64,
}

impl GapCone {
    fn kernel(&self) -> k::GapCone {
        k::GapCone {
            apex: vec(self.apex),
            axis: vec(self.axis),
            half: self.half,
        }
    }

    /// Height of `p` along the axis, from the apex ([`k::GapCone::height`]).
    #[must_use]
    pub fn height(&self, p: [f64; 3]) -> f64 {
        self.kernel().height(vec(p))
    }

    /// The point of the axis level with `p` ([`k::GapCone::centre_at`]).
    #[must_use]
    pub fn centre_at(&self, p: [f64; 3]) -> [f64; 3] {
        arr(self.kernel().centre_at(vec(p)))
    }

    /// Whether `p` lies on the cone's nappe within `tol` ([`k::GapCone::on_wall`]).
    #[must_use]
    pub fn on_wall(&self, p: [f64; 3], tol: f64) -> bool {
        self.kernel().on_wall(vec(p), tol)
    }

    /// Whether the straight edge from `a` to `b` is a ruling ([`k::GapCone::ruling`]).
    #[must_use]
    pub fn ruling(&self, a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
        self.kernel().ruling(vec(a), vec(b), tol)
    }

    /// Where the line `p0 + t u` meets the cone's nappe ([`k::GapCone::line_hits`]).
    #[must_use]
    pub fn line_hits(&self, p0: [f64; 3], u: [f64; 3], tol: f64) -> Vec<[f64; 3]> {
        self.kernel()
            .line_hits(vec(p0), vec(u), tol)
            .into_iter()
            .map(arr)
            .collect()
    }

    /// The centre and outward side of an edge round the cone ([`k::GapCone::round_side`]).
    #[must_use]
    pub fn round_side(
        &self,
        pts: &[[f64; 3]],
        a: [f64; 3],
        b: [f64; 3],
        tol: f64,
    ) -> Option<([f64; 3], [f64; 3])> {
        let pts: Vec<Vec3> = pts.iter().map(|p| vec(*p)).collect();
        self.kernel()
            .round_side(&pts, vec(a), vec(b), tol)
            .map(|(c, out)| (arr(c), arr(out)))
    }

    /// The plane `(n, d)` where this cone meets `other` ([`k::GapCone::meeting`]).
    #[must_use]
    pub fn meeting(&self, other: &GapCone, tol: f64) -> Option<([f64; 3], f64)> {
        self.kernel()
            .meeting(&other.kernel(), tol)
            .map(|(n, d)| (arr(n), d))
    }

    /// The plane with normal `n`'s section of the cone from `a` to `b`, as a rational quadratic
    /// curve over `[0, 1]` ([`k::GapCone::section`]).
    #[must_use]
    pub fn section(&self, n: [f64; 3], a: [f64; 3], b: [f64; 3], tol: f64) -> Option<Curve> {
        self.kernel()
            .section(vec(n), vec(a), vec(b), tol)
            .map(|homogeneous| Curve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: homogeneous.to_vec(),
            })
    }
}

/// The corners a corner at `p` of a stretching cone can move to: those ahead of `p` on the way
/// to the middle of the deleted face's corners `deleted` ([`k::corners_ahead`]).
#[must_use]
pub fn corners_ahead(p: [f64; 3], corners: &[[f64; 3]], deleted: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let corners: Vec<Vec3> = corners.iter().map(|c| vec(*c)).collect();
    let deleted: Vec<Vec3> = deleted.iter().map(|c| vec(*c)).collect();
    k::corners_ahead(vec(p), &corners, &deleted)
        .into_iter()
        .map(arr)
        .collect()
}

/// Whether two parametrisations of a surface at a point have their natural normals on the same
/// side ([`k::same_natural_side`]).
#[must_use]
pub fn same_natural_side(su: [f64; 3], sv: [f64; 3], tu: [f64; 3], tv: [f64; 3]) -> bool {
    k::same_natural_side(vec(su), vec(sv), vec(tu), vec(tv))
}

/// One sample of a curve on a surface: its surface parameters, the surface's partial derivatives
/// there and the curve's derivative.
pub type PcurveSample = ([f64; 2], [f64; 3], [f64; 3], [f64; 3]);

/// A C1 cubic pcurve over `[t0, t1]` through samples at equal steps of the curve's parameter:
/// each `(uv, su, sv, dp)` ([`k::hermite_pcurve`]).
#[must_use]
pub fn hermite_pcurve(samples: &[PcurveSample], t0: f64, t1: f64) -> Option<Curve2> {
    let samples: Vec<([f64; 2], Vec3, Vec3, Vec3)> = samples
        .iter()
        .map(|(uv, su, sv, dp)| (*uv, vec(*su), vec(*sv), vec(*dp)))
        .collect();
    k::hermite_pcurve(&samples, t0, t1).map(|(knots, points)| Curve2::Spline { knots, points })
}
