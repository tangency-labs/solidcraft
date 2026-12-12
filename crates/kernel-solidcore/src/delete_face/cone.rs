//! A cone neighbour that Delete Face stretches across the gap, as it does a cylinder: its corners
//! slide round the cone to where the neighbouring planes meet it, an edge round it stays a circle
//! about its axis, and where it closes along a plane it meets that plane in the plane's conic
//! section (a countersunk slot's end cone meeting the slot's raised wall in a hyperbola). The
//! geometry is the kernel's (`solidcore_ops::cone_gap`); this only takes the healer's points.

use solidcore_ops::cone_gap::GapCone;
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve, Curve2};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_services::brep::eval::SurfaceEval;

fn arr(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// The pcurve of the edge `curve` over `interval` (in the curve's direction) on the surface
/// `on` (a stretched cone's NURBS form), within `tol` of it. The parameters along a circle's form
/// or a conic on a cone's form are no polynomial in the edge's, so this is a C1 cubic through the
/// exact parameters and their rates at `SPANS` + 1 points: within 1e-9 mm of the edge on a
/// countersink's size.
pub(super) fn fitted_pcurve(on: &SurfaceEval, curve: &Curve, [t0, t1]: [f64; 2], tol: f64) -> Option<Curve2> {
    const SPANS: u32 = 64;
    let ev = solidcraft_kernel_services::brep::eval::CurveEval::new(curve).ok()?;
    let h = (t1 - t0) / f64::from(SPANS);
    if h.is_nan() || h <= 0.0 {
        return None;
    }
    let mut samples = Vec::new();
    let mut near: Option<[f64; 2]> = None;
    for i in 0..=SPANS {
        let t = if i == SPANS { t1 } else { t0 + h * f64::from(i) };
        let (p, dp) = ev.derivs(t)?;
        let uv = on.project(p, near, tol)?;
        let (at, su, sv) = on.derivs(uv[0], uv[1])?;
        if at.dist(p) > tol {
            return None;
        }
        samples.push((uv, arr(su), arr(sv), arr(dp)));
        near = Some(uv);
    }
    solidcore_ops::cone_gap::hermite_pcurve(&samples, t0, t1)
}

/// The corners of `corners` a corner at `p` of a stretching cone can move to: those ahead of it
/// on the way to the middle of the deleted face's corners `deleted`, or all where none is.
pub(super) fn corners_ahead(p: Vec3, corners: &[Vec3], deleted: &[Vec3]) -> Vec<Vec3> {
    let corners: Vec<[f64; 3]> = corners.iter().map(|c| arr(*c)).collect();
    let deleted: Vec<[f64; 3]> = deleted.iter().map(|c| arr(*c)).collect();
    solidcore_ops::cone_gap::corners_ahead(arr(p), &corners, &deleted).into_iter().map(Vec3::from).collect()
}

/// Whether two parametrisations of a surface at a point, by their partial derivatives, have their
/// natural normals on the same side.
pub(super) fn same_natural_side(su: Vec3, sv: Vec3, tu: Vec3, tv: Vec3) -> bool {
    solidcore_ops::cone_gap::same_natural_side(arr(su), arr(sv), arr(tu), arr(tv))
}

/// A cone: apex, unit axis (into the cone, away from the apex) and half angle.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cone {
    pub apex: Vec3,
    pub axis: Vec3,
    pub half: f64,
}

impl Cone {
    fn ops(&self) -> GapCone {
        GapCone { apex: arr(self.apex), axis: arr(self.axis), half: self.half }
    }

    /// Whether `p` lies on the cone's nappe within `tol` (distance from the surface).
    pub fn on_wall(&self, p: Vec3, tol: f64) -> bool {
        self.ops().on_wall(arr(p), tol)
    }

    /// Whether the straight edge from `a` to `b` lies on the cone: a ruling through the apex.
    pub fn ruling(&self, a: Vec3, b: Vec3, tol: f64) -> bool {
        self.ops().ruling(arr(a), arr(b), tol)
    }

    /// Where the line `p0 + t u` meets the cone's nappe.
    pub fn line_hits(&self, p0: Vec3, u: Vec3, tol: f64) -> Vec<Vec3> {
        self.ops().line_hits(arr(p0), arr(u), tol).into_iter().map(Vec3::from).collect()
    }

    /// The centre and outward side of an edge round the cone (a circle about its axis) from `a`
    /// to `b`, from samples `pts` of the edge.
    pub fn round_side(&self, pts: &[Vec3], a: Vec3, b: Vec3, tol: f64) -> Option<(Vec3, Vec3)> {
        let pts: Vec<[f64; 3]> = pts.iter().map(|p| arr(*p)).collect();
        self.ops().round_side(&pts, arr(a), arr(b), tol).map(|(c, out)| (Vec3::from(c), Vec3::from(out)))
    }

    /// The plane `n·x = d` where this cone meets `other`, the same cone moved across its axis (a
    /// countersink's two ends). `None` for cones not so placed, or one and the same cone.
    pub fn meeting(&self, other: &Cone, tol: f64) -> Option<(Vec3, f64)> {
        self.ops().meeting(&other.ops(), tol).map(|(n, d)| (Vec3::from(n), d))
    }

    /// The section of the cone by the plane through `a` and `b` with normal `n`, from `a` to `b`,
    /// exactly: a rational quadratic arc (t from 0 to 1). `None` where it is no single conic arc.
    pub fn section(&self, n: Vec3, a: Vec3, b: Vec3, tol: f64) -> Option<Curve> {
        self.ops().section(arr(n), arr(a), arr(b), tol)
    }
}
