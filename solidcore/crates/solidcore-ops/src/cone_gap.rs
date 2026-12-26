//! [`solidcore::surface::cone_gap`] on plain numbers and record curves.

use solidcore::geom::vector3d::Vec3;
use solidcore::surface::cone_gap as k;
use solidcore_record::brep::{Curve, Curve2, Surface};

use crate::error::{Error, Result};
use crate::session::run_on;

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

/// A pcurve of `curve` (a spline or line record, over `interval` of its parameter) on `surface` (a
/// spline record, over `domain`, in its own parameters) whose every point is proved within
/// `tol` of the curve's point at the same parameter
/// ([`solidcore::query::proved_pcurve::proved_pcurve`]): a degree-1 spline from the interval's
/// start to its end. `None` where that is not proved, for a surface that is no spline, or for
/// a curve that is neither a spline nor a line.
///
/// # Errors
/// [`Error::Record`] for a record the kernel cannot take; the kernel's errors.
pub fn proved_pcurve(
    surface: &Surface,
    domain: [[f64; 2]; 2],
    curve: &Curve,
    interval: [f64; 2],
    tol: f64,
) -> Result<Option<Curve2>> {
    let s = solidcore_convert::surface(surface).map_err(|e| Error::Record(e.to_string()))?;
    let c = solidcore_convert::curve(curve).map_err(|e| Error::Record(e.to_string()))?;
    let made = run_on("proved_pcurve", &[], |k| {
        solidcore::query::proved_pcurve::proved_pcurve(k, &s, domain, &c, interval, tol)
    })?;
    Ok(made.map(|(knots, points)| Curve2::Spline { knots, points }))
}
