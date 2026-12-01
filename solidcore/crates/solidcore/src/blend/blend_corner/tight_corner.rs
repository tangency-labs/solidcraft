//! Tight-corner bridge (tangency-labs/solidcraft#17346 / solidcore#2546): a constant circular round of
//! radius `R` passing across a tighter same-convexity vertical corner cylinder of radius `r < R`
//! (either a concave pocket corner or a convex outer corner) between two planar walls square to
//! the base plane (pocket floor or outer top/bottom face).
//!
//! Concave-over-concave and convex-over-convex are exact solid/air geometric duals: in both
//! cases, when a rolling ball of radius `R` runs along a tangent chain `W1/F -> Cr/F -> W2/F`,
//! the ball lies inside `Cr` and does not fit (`1 - R/r < 0`), while the two flanking straight
//! rounds on `W1/F` and `W2/F` still exist and their base-plane rails meet at the exact
//! sharp-corner offset point `P` on `F`, at distance `R` from both walls `W1` and `W2`:
//!
//! - Let `n_F` be the unit ball-side normal of the base plane `F` (into air / upward on a
//!   concave pocket floor; into material / downward on a convex top face), `O_r` the point of
//!   `Cr`'s axis in `F`, and `n_1`, `n_2` (square to `n_F`) the unit ball-side normals of the
//!   flanking walls `W1`, `W2` (pointing toward `O_r`).
//! - The wall contacts on `F` are `V_1 = O_r - r n_1` and `V_2 = O_r - r n_2`; the turn angle
//!   is `theta_0 = acos(n_1 . n_2) in (0, pi)`, with half-angle cosine
//!   `c_h = cos(theta_0 / 2) = ||n_1 + n_2|| / 2` and unit bisector
//!   `b = (n_1 + n_2) / ||n_1 + n_2||`.
//! - The virtual sharp corner is `V_0 = O_r - (r / c_h) b`, the base apex is
//!   `P = O_r + ((R - r) / c_h) b`, and the wall rail ends on `Cr` are `U_i = V_i + R n_F`.
//! - The corner surface is the exact degree-(2, 2) rational Bézier patch with `3 x 3` control
//!   net:
//!   - `v = 0` (arc on `Cr` at offset `R` along `n_F`): `[U_1, V_0 + R n_F, U_2]`, weights `[1, c_h, 1]`
//!   - `v` middle row (on `F`): `[V_1, V_0, V_2]`, weights `[1/sqrt(2), c_h/sqrt(2), 1/sqrt(2)]`
//!   - `v = 1` (degenerate pole on `F`): `[P, P, P]`, weights `[1, c_h, 1]`
//!
//! Properties proved by direct algebra (zero approximation error):
//! 1. Along `v = 0`, the patch lies on the cylinder `Cr` at offset `R` and meets `Cr` with exact
//!    G1 continuity (`dS/dv` is purely along `-n_F`).
//! 2. Along `u = 0` and `u = 1`, the seam curves are the exact rational quadratic planar
//!    quarter-ellipses `[U_i, V_i, P]` (weights `[1, 1/sqrt(2), 1]`), lying identically on the
//!    flanking `R`-cylinders and meeting them with exact G1 continuity (`dS/du` is purely along
//!    each cylinder's ruling).
//! 3. At the pole `v = 1`, the limiting tangent plane is the base plane `F` (exact G1 to `F`),
//!    with strictly regular non-folding normal throughout `(0, 1) x (0, 1)`.
//! 4. At `R = r`, `P = O_r` and the patch coincides identically with the exact corner sphere of
//!    radius `r` about `O_r + r n_F`; as `r -> 0+`, it limits continuously to the sharp mitre.
//!
//! Not upstream. No recursion.

use core::f64::consts::FRAC_1_SQRT_2;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::blend::blend_corner::ball::BallSolvers;
use crate::blend::blend_corner::{
    bernstein_product_21, foot_on_surface, rational_span, BlendCorner, BlendCornerEvent, BlendEnd,
    BlendTurn,
};
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
use crate::blend::fillet_geom::p1::{
    FilStatus, FilletBrep, FilletEdgeType, FilletSolverId, FilletVertexType,
};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::blend::fillet_section::station::as_b_spline;
use crate::blend::fillet_solver::p1::{FilletSolver, FilletSurfaceGeneratorType};
use crate::blend::fillet_solver::p2::{store_parts, FilletGeomParts};
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::global_solver::SolverOperation;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::implicit::{lies_on, AnalyticSupport};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP_CREATE: &str = "blend::blend_corner::tight_corner::TightCornerSpec::new";
const OP_BRIDGE: &str = "blend::blend_corner::tight_corner";

/// Minimum half-turn cosine `cos(theta_0 / 2)` accepted (keeps the sharp-corner control point
/// finite and well-conditioned; corresponds to turn angles up to ~179.988 deg).
const MIN_HALF_TURN_COS: f64 = 1.0e-4;

/// Maximum `|n_i . n_F|` tolerated for walls square to the floor plane.
const ORTHO_TOL: f64 = 1.0e-6;

/// Minimum `1 - cos(theta_0 / 2)` accepted (excludes parallel walls `theta_0 ~ 0`).
const MIN_TURN_DROP: f64 = 1.0e-10;

/// Relative tolerance for certifying the lifted rational cubic UV curve on a flanking cylinder.
const UV_LIFT_REL_TOL: f64 = 1.0e-12;

/// The exact geometric specification of a tight-corner corner patch where a floor round of
/// radius `round_radius` (`R >= r`) crosses a concave vertical cylinder of radius
/// `corner_radius` (`r`) between two planar walls square to the floor plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TightCornerSpec {
    /// Point `O_r` on the vertical concave cylinder's axis, lying in the floor plane `F`.
    pub axis_origin: Point3,
    /// Unit outward normal `n_F` of the floor plane `F` (pointing into air / toward the ball).
    pub base_normal: Vec3,
    /// Unit outward normals `[n_1, n_2]` of the two flanking planar walls (pointing into air /
    /// toward `O_r`), ordered from the start (`u = 0`) to the end (`u = 1`) of the arc edge.
    pub wall_normals: [Vec3; 2],
    /// Radius `r > 0` of the vertical concave cylinder `Cr`.
    pub corner_radius: f64,
    /// Radius `R >= r` of the floor round.
    pub round_radius: f64,
}

fn is_finite_point(p: Point3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

/// Extracts `(axis_point, unit_axis, radius)` from a cylindrical support surface and proves via
/// [`lies_on`] that its NURBS form lies on that exact cylinder.
fn certified_cylinder(k: &Kernel, surface: &Surface, tol: f64) -> Result<(Point3, Vec3, f64)> {
    let form = as_b_spline(k, surface)?
        .map(std::borrow::Cow::into_owned)
        .ok_or_else(|| {
            SolidError::invalid_input(OP_CREATE, "tight-corner cylinder support has no NURBS form")
        })?;
    if let Some(AnalyticSupport::Cylinder { placement, radius }) = AnalyticSupport::of(surface) {
        let cyl = AnalyticSupport::Cylinder { placement, radius }.implicit();
        if !lies_on(&form, &cyl)? {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner cylinder support's form is off its analytic cylinder",
            ));
        }
        let axis = placement.x_axis().cross(placement.y_axis()).unitize()?;
        return Ok((placement.origin(), axis, radius));
    }
    let mid = surface.natural_uv_domain_with_nurb(k)?.mid();
    let q = BlendQuadric::from_surface(k, surface, mid, tol)?;
    if q.kind != QuadricKind::Cylinder || !(q.radius.is_finite() && q.radius > EFF_ZERO) {
        return Err(SolidError::invalid_input(
            OP_CREATE,
            "tight-corner corner support is not a circular cylinder",
        ));
    }
    let axis = q.dir.unitize()?;
    let ref_vec = if axis.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let x_axis = axis.cross(ref_vec).unitize()?;
    let y_axis = axis.cross(x_axis).unitize()?;
    let placement = Axis2Placement::from_stored(q.point, x_axis, y_axis);
    let cyl = AnalyticSupport::Cylinder {
        placement,
        radius: q.radius,
    }
    .implicit();
    if !lies_on(&form, &cyl)? {
        return Err(SolidError::invalid_input(
            OP_CREATE,
            "tight-corner cylinder support's form is off its derived cylinder",
        ));
    }
    Ok((q.point, axis, q.radius))
}

impl TightCornerSpec {
    /// Derives the tight-corner specification, virtual sharp corner `V_0`, and exact floor apex
    /// `P` (intersection of the base plane `F` with both flanking wall planes offset by
    /// `round_radius`) directly from the four actual support surfaces (`base`, `cylinder`,
    /// `walls`), using `(ball_base_hint, ball_wall_hints)` to orient the plane normals onto the
    /// ball side and verify alignment.
    ///
    /// Proves that `base` and `walls` are planes, `cylinder` is a certified circular cylinder
    /// perpendicular to `base`, both walls are perpendicular to `base` and tangent to `cylinder`
    /// on the ball side, and `0 < r <= round_radius`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if any support face fails its geometric certification or precondition.
    #[allow(clippy::too_many_arguments)]
    pub fn derive_from_supports(
        k: &Kernel,
        base: &Surface,
        cylinder: &Surface,
        walls: [&Surface; 2],
        round_radius: f64,
        ball_base_hint: Vec3,
        ball_wall_hints: [Vec3; 2],
        tol: f64,
    ) -> Result<(Self, Point3, Point3)> {
        if !(round_radius.is_finite() && round_radius > EFF_ZERO && tol.is_finite() && tol > 0.0) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner round radius and tolerance must be finite and positive",
            ));
        }
        let hint_base = ball_base_hint.unitize()?;
        let hint_w0 = ball_wall_hints[0].unitize()?;
        let hint_w1 = ball_wall_hints[1].unitize()?;

        let (cyl_point, cyl_axis, r) = certified_cylinder(k, cylinder, tol)?;
        if !(r.is_finite() && r > EFF_ZERO && round_radius + EFF_ZERO >= r) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner cylinder radius must satisfy 0 < r <= R",
            ));
        }
        let sin_tol = (tol / r).clamp(1.0e-9, 1.0e-3);

        let bp = base.is_planar(k, tol)?;
        if !bp.is_planar {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner base support is not planar",
            ));
        }
        let n_f = if bp.normal.dot(hint_base) >= 0.0 {
            bp.normal
        } else {
            -bp.normal
        }
        .unitize()?;
        if n_f.cross(hint_base).length() > sin_tol {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner base plane normal disagrees with ball-side normal",
            ));
        }
        if cyl_axis.cross(n_f).length() > sin_tol.max(ORTHO_TOL) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner cylinder axis is not perpendicular to the base plane",
            ));
        }
        let axis_origin = cyl_point - n_f * (cyl_point - bp.point).dot(n_f);

        let [w0, w1] = walls;
        let wp0 = w0.is_planar(k, tol)?;
        let wp1 = w1.is_planar(k, tol)?;
        if !wp0.is_planar || !wp1.is_planar {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner flanking wall supports must be planar",
            ));
        }
        let orient_wall = |n: Vec3, hint: Vec3| -> Result<Vec3> {
            let oriented = if n.dot(hint) >= 0.0 { n } else { -n }.unitize()?;
            if oriented.cross(hint).length() > sin_tol {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "tight-corner wall plane normal disagrees with ball-side normal",
                ));
            }
            if oriented.dot(n_f).abs() > sin_tol.max(ORTHO_TOL) {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "tight-corner wall plane is not perpendicular to the base plane",
                ));
            }
            Ok(oriented)
        };
        let n0 = orient_wall(wp0.normal, hint_w0)?;
        let n1 = orient_wall(wp1.normal, hint_w1)?;
        if ((axis_origin - wp0.point).dot(n0) - r).abs() > tol
            || ((axis_origin - wp1.point).dot(n1) - r).abs() > tol
        {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner flanking walls are not tangent to the corner cylinder on the ball side",
            ));
        }

        // Project wall normals strictly orthogonal to n_f and solve the exact 3-plane intersections
        // for the virtual sharp corner V_0 = F ∩ W1 ∩ W2 and the offset-by-R corner centre
        // P = F ∩ (W1 + R n1) ∩ (W2 + R n2).
        let n0_h = (n0 - n_f * n0.dot(n_f)).unitize()?;
        let n1_h = (n1 - n_f * n1.dot(n_f)).unitize()?;
        let det_12 = n0_h.cross(n1_h).dot(n_f);
        if det_12.abs() <= 1.0e-6 {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner flanking walls are parallel or anti-parallel",
            ));
        }
        let d0_sharp = (wp0.point - axis_origin).dot(n0_h);
        let d1_sharp = (wp1.point - axis_origin).dot(n1_h);
        let u1 = n1_h.cross(n_f);
        let u2 = n_f.cross(n0_h);
        let inv_det = 1.0 / det_12;
        let v_sharp = axis_origin + (u1 * d0_sharp + u2 * d1_sharp) * inv_det;
        let p_apex = axis_origin
            + (u1 * (d0_sharp + round_radius) + u2 * (d1_sharp + round_radius)) * inv_det;

        let spec = Self::new(axis_origin, n_f, [n0_h, n1_h], r, round_radius)?;
        Ok((spec, v_sharp, p_apex))
    }
    /// Validates and constructs a [`TightCornerSpec`].
    ///
    /// Checks finiteness, `corner_radius > 0`, `round_radius >= corner_radius`, unit normals,
    /// walls perpendicular to the floor plane, and a strict concave turn angle `theta_0 in (0, pi)`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if any geometric precondition fails.
    pub fn new(
        axis_origin: Point3,
        base_normal: Vec3,
        wall_normals: [Vec3; 2],
        corner_radius: f64,
        round_radius: f64,
    ) -> Result<Self> {
        let [w0, w1] = wall_normals;
        if !is_finite_point(axis_origin)
            || !is_finite_point(base_normal)
            || !is_finite_point(w0)
            || !is_finite_point(w1)
            || !corner_radius.is_finite()
            || !round_radius.is_finite()
        {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner's numbers must be finite",
            ));
        }
        if corner_radius <= EFF_ZERO || round_radius + EFF_ZERO < corner_radius {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner requires 0 < corner_radius <= round_radius",
            ));
        }
        let nf = base_normal.unitize()?;
        let n0 = w0.unitize()?;
        let n1 = w1.unitize()?;
        if n0.dot(nf).abs() > ORTHO_TOL || n1.dot(nf).abs() > ORTHO_TOL {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner's walls must be perpendicular to the floor plane",
            ));
        }
        // Project wall normals strictly orthogonal to n_F and re-unitize so every derived
        // point lies in the floor plane to machine precision.
        let n0 = (n0 - nf * n0.dot(nf)).unitize()?;
        let n1 = (n1 - nf * n1.dot(nf)).unitize()?;
        let sum = n0 + n1;
        let half_cos = 0.5 * sum.length();
        if !(half_cos > MIN_HALF_TURN_COS && 1.0 - half_cos > MIN_TURN_DROP) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner requires a strict turn angle between 0 and pi",
            ));
        }
        let round_radius = round_radius.max(corner_radius);
        Ok(Self {
            axis_origin,
            base_normal: nf,
            wall_normals: [n0, n1],
            corner_radius,
            round_radius,
        })
    }

    /// Validates an already-normalized [`TightCornerSpec`] read from a record or definition
    /// without altering its stored floating-point bits (so record round-trip is bit-exact).
    ///
    /// # Errors
    ///
    /// `InvalidInput` if any vector is non-unit, non-orthogonal, or any scalar precondition fails.
    pub fn from_stored(self) -> Result<Self> {
        let [w0, w1] = self.wall_normals;
        if !is_finite_point(self.axis_origin)
            || !is_finite_point(self.base_normal)
            || !is_finite_point(w0)
            || !is_finite_point(w1)
            || !self.corner_radius.is_finite()
            || !self.round_radius.is_finite()
        {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner's numbers must be finite",
            ));
        }
        if self.corner_radius <= EFF_ZERO || self.round_radius + EFF_ZERO < self.corner_radius {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner requires 0 < corner_radius <= round_radius",
            ));
        }
        for v in [self.base_normal, w0, w1] {
            if (v.length() - 1.0).abs() > ORTHO_TOL {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "a tight-corner corner's stored normals must be unit vectors",
                ));
            }
        }
        if w0.dot(self.base_normal).abs() > ORTHO_TOL || w1.dot(self.base_normal).abs() > ORTHO_TOL
        {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner's walls must be perpendicular to the floor plane",
            ));
        }
        let half_cos = 0.5 * (w0 + w1).length();
        if !(half_cos > MIN_HALF_TURN_COS && 1.0 - half_cos > MIN_TURN_DROP) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner requires a strict turn angle between 0 and pi",
            ));
        }
        Ok(self)
    }

    /// Half-angle cosine `c_h = cos(theta_0 / 2) = ||n_1 + n_2|| / 2 in (0, 1)`.
    #[must_use]
    pub fn half_turn_cos(&self) -> f64 {
        let [n0, n1] = self.wall_normals;
        0.5 * (n0 + n1).length()
    }

    /// Unit bisector `b = (n_1 + n_2) / ||n_1 + n_2||`, pointing from the virtual sharp corner
    /// into the pocket interior along the floor plane.
    ///
    /// # Errors
    ///
    /// Those of `Vec3::unitize` if the spec was constructed without [`Self::new`].
    pub fn bisector(&self) -> Result<Vec3> {
        let [n0, n1] = self.wall_normals;
        (n0 + n1).unitize()
    }

    /// Virtual sharp corner `V_0 = O_r - (r / c_h) b` in the floor plane `F`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `half_turn_cos` is degenerate.
    pub fn sharp_corner(&self) -> Result<Point3> {
        let ch = self.half_turn_cos();
        if ch <= MIN_HALF_TURN_COS {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "degenerate half-turn cosine",
            ));
        }
        let b = self.bisector()?;
        Ok(self.axis_origin - b * (self.corner_radius / ch))
    }

    /// Exact floor apex `P = O_r + ((R - r) / c_h) b` in the floor plane `F`, at distance `R`
    /// from both walls `W1` and `W2`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `half_turn_cos` is degenerate.
    pub fn base_apex(&self) -> Result<Point3> {
        let ch = self.half_turn_cos();
        if ch <= MIN_HALF_TURN_COS {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "degenerate half-turn cosine",
            ));
        }
        let b = self.bisector()?;
        Ok(self.axis_origin + b * ((self.round_radius - self.corner_radius) / ch))
    }

    /// Wall-floor tangent contact points `[V_1, V_2] = [O_r - r n_1, O_r - r n_2]` on `F`.
    #[must_use]
    pub fn wall_contacts(&self) -> [Point3; 2] {
        let [n0, n1] = self.wall_normals;
        [
            self.axis_origin - n0 * self.corner_radius,
            self.axis_origin - n1 * self.corner_radius,
        ]
    }

    /// Top wall rail endpoints `[U_1, U_2] = [V_1 + R n_F, V_2 + R n_F]` on `Cr` at height `R`.
    #[must_use]
    pub fn wall_rail_ends(&self) -> [Point3; 2] {
        let [v0, v1] = self.wall_contacts();
        let up = self.base_normal * self.round_radius;
        [v0 + up, v1 + up]
    }

    /// Orthogonal floor contact points `[Q_1, Q_2] = [V_1 + R n_1, V_2 + R n_2]` of the two
    /// flanking `R`-cylinders at stations `V_1` and `V_2`.
    #[must_use]
    pub fn flanking_base_contacts(&self) -> [Point3; 2] {
        let [v0, v1] = self.wall_contacts();
        let [n0, n1] = self.wall_normals;
        [v0 + n0 * self.round_radius, v1 + n1 * self.round_radius]
    }

    /// Unit tangent directions `[t_1, t_2]` along walls `W1` and `W2` in the floor plane,
    /// pointing away from the virtual sharp corner `V_0` toward the interiors of the flanking
    /// edges (`V_i - V_0`).
    ///
    /// # Errors
    ///
    /// Those of [`Self::sharp_corner`] and `Vec3::unitize`.
    pub fn flanking_wall_tangents(&self) -> Result<[Vec3; 2]> {
        let v0 = self.sharp_corner()?;
        let [c0, c1] = self.wall_contacts();
        Ok([(c0 - v0).unitize()?, (c1 - v0).unitize()?])
    }

    /// Overhang distance `(R - r) tan(theta_0 / 2)` by which the floor apex `P` lies inside each
    /// flanking straight edge past its tangent vertex `V_i`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `half_turn_cos` is degenerate.
    pub fn base_setback_from_tangent(&self) -> Result<f64> {
        let ch = self.half_turn_cos();
        if ch <= MIN_HALF_TURN_COS {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "degenerate half-turn cosine",
            ));
        }
        let sh = (1.0 - ch * ch).max(0.0).sqrt();
        Ok((self.round_radius - self.corner_radius) * (sh / ch))
    }

    /// Builds the canonical exact `3 x 3` rational biquadratic Bézier surface (`u` from `V_1` to
    /// `V_2`, `v = 0` at top arc `U_1 -> U_2`, `v = 1` at degenerate floor pole `P`).
    ///
    /// # Errors
    ///
    /// Those of [`Self::sharp_corner`], [`Self::base_apex`], and [`BSplineSurface::create_canonical`].
    pub fn patch(&self) -> Result<BSplineSurface> {
        self.patch_for_rails(false)
    }

    /// Builds the exact `3 x 3` rational biquadratic Bézier surface oriented for a fillet solver's
    /// rail order: `u in [0, 1]` runs from `V_1` (`side 0`) to `V_2` (`side 1`); when
    /// `base_is_rail0` is `false`, `v = 0` is the cylinder top arc and `v = 1` is the floor
    /// apex pole `P`; when `base_is_rail0` is `true`, `v = 0` is `P` and `v = 1` is the top arc.
    ///
    /// # Errors
    ///
    /// Those of [`Self::sharp_corner`], [`Self::base_apex`], and [`BSplineSurface::create_canonical`].
    pub fn patch_for_rails(&self, base_is_rail0: bool) -> Result<BSplineSurface> {
        let v_sharp = self.sharp_corner()?;
        let p_apex = self.base_apex()?;
        self.patch_from_points(base_is_rail0, v_sharp, p_apex)
    }

    /// Builds the exact `3 x 3` rational biquadratic Bézier surface from explicit virtual sharp
    /// corner `v_sharp` (`F ∩ W1 ∩ W2`) and floor apex `p_apex` (`F ∩ (W1 + R n1) ∩ (W2 + R n2)`),
    /// derived directly from the actual support faces.
    ///
    /// # Errors
    ///
    /// Those of [`BSplineSurface::create_canonical`].
    pub fn patch_from_points(
        &self,
        base_is_rail0: bool,
        v_sharp: Point3,
        p_apex: Point3,
    ) -> Result<BSplineSurface> {
        let ch = self.half_turn_cos();
        let [v0, v1] = self.wall_contacts();
        let up = self.base_normal * self.round_radius;

        let base_row = [v0, v_sharp, v1];
        let top_row = [v0 + up, v_sharp + up, v1 + up];
        let pole_row = [p_apex, p_apex, p_apex];
        let wu = [1.0, ch, 1.0];
        let wv = [1.0, FRAC_1_SQRT_2, 1.0];

        // Control points in u-major order: index = i * 3 + j.
        let mut points = [Point3::default(); 9];
        let mut weights = [0.0_f64; 9];
        let mut idx = 0_usize;
        for (((&top_p, &base_p), &pole_p), &w_u) in
            top_row.iter().zip(&base_row).zip(&pole_row).zip(&wu)
        {
            let cols = if base_is_rail0 {
                [pole_p, base_p, top_p]
            } else {
                [top_p, base_p, pole_p]
            };
            for (&pt, &w_v) in cols.iter().zip(&wv) {
                if let (Some(p_slot), Some(w_slot)) = (points.get_mut(idx), weights.get_mut(idx)) {
                    *p_slot = pt;
                    *w_slot = w_u * w_v;
                }
                idx += 1;
            }
        }
        let knots = [0.0, 1.0];
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 2,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[3, 3],
            u_knots: &knots,
            v_knots: &knots,
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: Some(&weights),
            uv_domain: None,
        })
    }

    /// Exact 3D rational quadratic elliptical seam curve along `side` (`0` = `V_1`, `1` = `V_2`)
    /// over `[0, 1]`.
    ///
    /// When `from_wall_to_floor` is `true`, the curve runs from `U_i` (`s = 0`) through control
    /// point `V_i` to `P` (`s = 1`); otherwise from `P` (`s = 0`) through `V_i` to `U_i` (`s = 1`).
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `side > 1`; those of [`Self::base_apex`] and curve creation.
    pub fn seam_curve(&self, side: usize, from_wall_to_floor: bool) -> Result<BSplineCurve> {
        let [v0, v1] = self.wall_contacts();
        let [u0, u1] = self.wall_rail_ends();
        let (v_pt, u_pt) = match side {
            0 => (v0, u0),
            1 => (v1, u1),
            _ => {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "tight-corner seam side must be 0 or 1",
                ))
            }
        };
        let p_apex = self.base_apex()?;
        let pts = if from_wall_to_floor {
            [u_pt, v_pt, p_apex]
        } else {
            [p_apex, v_pt, u_pt]
        };
        let weights = [1.0, FRAC_1_SQRT_2, 1.0];
        rational_span(
            3,
            2,
            &pts,
            &weights,
            BSplineCurveForm::EllipticArc,
            [0.0, 1.0],
        )
    }

    /// Exact 2D UV trim curve of the seam along `side` (`0` -> `u = 0`, `1` -> `u = 1`) on
    /// [`Self::patch_for_rails`], parameterized on `[0, 1]` to match [`Self::seam_curve`]
    /// pointwise identically (`S(uv(s)) == C(s)` for all `s in [0, 1]`).
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `side > 1`; those of line segment creation.
    pub fn patch_seam_uv_curve(
        &self,
        side: usize,
        base_is_rail0: bool,
        from_wall_to_floor: bool,
    ) -> Result<BSplineCurve> {
        let u = match side {
            0 => 0.0,
            1 => 1.0,
            _ => {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "tight-corner seam side must be 0 or 1",
                ))
            }
        };
        let (v_wall, v_floor) = if base_is_rail0 {
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        };
        let (v0, v1) = if from_wall_to_floor {
            (v_wall, v_floor)
        } else {
            (v_floor, v_wall)
        };
        BSplineCurve::create_line_segment(2, Point3::new(u, v0, 0.0), Point3::new(u, v1, 0.0))
    }

    /// Exact 2D rational cubic UV trim curve of `seam_3d` on a flanking cylindrical round
    /// `cylinder_surface`, parameterized on `seam_3d.natural_interval()` (`[0, 1]`).
    ///
    /// Because `seam_3d` is a planar rational quadratic ellipse `[1, 1/sqrt(2), 1]` lying on a
    /// circular cylinder whose rational parameterization is linear along the ruling and Möbius
    /// across the circular arc, its exact UV lift is a rational cubic with denominator
    /// `W(s) (g s + 1)`. Returns `Ok(None)` if `cylinder_surface` does not admit this exact lift
    /// within `1e-12 * size`.
    ///
    /// # Errors
    ///
    /// Those of surface evaluation, curve drop, foot solving, and curve creation.
    pub fn cylinder_seam_uv_curve(
        k: &Kernel,
        cylinder_surface: &Surface,
        seam_3d: &Curve,
        tol: f64,
    ) -> Result<Option<BSplineCurve>> {
        let curve_ivl = seam_3d.natural_interval();
        let domain = cylinder_surface.natural_uv_domain_with_nurb(k)?;
        let dropped = cylinder_surface
            .drop_curve::<NoObject>(k, &domain, seam_3d, &curve_ivl, tol, false, None, true)?;
        let ([drop], false) = (dropped.uv_curves.as_slice(), dropped.max_drop_to_surf > tol) else {
            return Ok(None);
        };
        let at_s = [0.0, 0.5, 1.0, 0.25, 0.75, 0.125, 0.875];
        let mut uv_at = [Point2::default(); 7];
        let mut on = [Point3::default(); 7];
        let mut max_coord = 0.0_f64;
        for (kk, &s_at) in at_s.iter().enumerate() {
            let guess = drop.evaluate_point(k, drop.natural_interval().evaluate(s_at))?;
            let p = seam_3d.evaluate_point(k, curve_ivl.evaluate(s_at))?;
            max_coord = max_coord.max(p.max_dimension());
            let Some(found) =
                foot_on_surface(k, cylinder_surface, p, Point2::new(guess.x, guess.y))?
            else {
                return Ok(None);
            };
            if let (Some(uv_slot), Some(on_slot)) = (uv_at.get_mut(kk), on.get_mut(kk)) {
                *uv_slot = found;
                *on_slot = p;
            }
        }
        let ws = [1.0, FRAC_1_SQRT_2, 1.0];
        let size = 1.0 + max_coord;
        let coord = |kk: usize, dir: usize| -> f64 {
            uv_at
                .get(kk)
                .map_or(0.0, |p| if dir == 0 { p.x } else { p.y })
        };
        for across in 0..2_usize {
            let p0 = coord(0, across);
            let ph = coord(1, across);
            let p1 = coord(2, across);
            if (ph - p1).abs() <= EFF_ZERO {
                continue;
            }
            let gg = (p1 + p0 - 2.0 * ph) / (ph - p1);
            let l1 = 1.0 + gg;
            if l1 <= 0.0 {
                continue;
            }
            let l = [1.0, l1];
            let num = [p0, p1 * l1];
            let along = 1 - across;
            let u0 = coord(0, along);
            let uh = coord(1, along);
            let u1 = coord(2, along);
            let [w0, w1, w2] = ws;
            let wh = 0.25 * (w0 + 2.0 * w1 + w2);
            let n = [u0 * w0, 0.5 * (4.0 * uh * wh - u0 * w0 - u1 * w2), u1 * w2];
            let den = bernstein_product_21(ws, l);
            let along_c = bernstein_product_21(n, l);
            let across_c = bernstein_product_21(ws, num);
            let mut uv_points = Vec::new();
            let mut positive_den = true;
            for ((&dj, &aj), &cj) in den.iter().zip(&along_c).zip(&across_c) {
                if dj <= EFF_ZERO {
                    positive_den = false;
                    break;
                }
                let da = aj / dj;
                let dc = cj / dj;
                uv_points.push(if across == 1 {
                    Point3::new(da, dc, 0.0)
                } else {
                    Point3::new(dc, da, 0.0)
                });
            }
            if !positive_den {
                continue;
            }
            let try_uv = rational_span(
                2,
                3,
                &uv_points,
                &den,
                BSplineCurveForm::Unspecified,
                [curve_ivl.min(), curve_ivl.max()],
            )?;
            let mut holds = true;
            for (&s_at, &want) in at_s.iter().zip(&on) {
                let w_pt = try_uv.evaluate_point(try_uv.natural_interval().evaluate(s_at))?;
                let on_round = cylinder_surface.evaluate_point(k, Point2::new(w_pt.x, w_pt.y))?;
                if on_round.distance(want) > UV_LIFT_REL_TOL * size {
                    holds = false;
                    break;
                }
            }
            if holds {
                return Ok(Some(try_uv));
            }
        }
        Ok(None)
    }

    /// Builds [`FilletGeomParts`] for the tight-corner patch derived directly from its four
    /// actual support surfaces (`base`, `cylinder`, `walls`), attaching its certified
    /// [`crate::surface::procedural_blend::corner::CornerDefinition`] (`TightCorner`, bound `0`).
    ///
    /// # Errors
    ///
    /// Those of support derivation, patch creation, corner definition attachment, and iso-curve
    /// extraction.
    #[allow(clippy::too_many_arguments)]
    pub fn build_fillet_geom_parts(
        &self,
        k: &Kernel,
        base: &Surface,
        cylinder: &Surface,
        walls: [&Surface; 2],
        base_is_rail0: bool,
        tol: f64,
    ) -> Result<FilletGeomParts> {
        use crate::surface::procedural_blend::corner::CornerDefinition;
        let (derived, v_sharp, p_apex) = Self::derive_from_supports(
            k,
            base,
            cylinder,
            walls,
            self.round_radius,
            self.base_normal,
            self.wall_normals,
            tol,
        )?;
        let net = derived.patch_from_points(base_is_rail0, v_sharp, p_apex)?;
        let mut surface = Surface::from(net);
        let definition = CornerDefinition::tight_corner(k, base, cylinder, walls, derived, tol)?;
        surface.set_corner_definition(definition);

        let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
        let rail_crv0 = surface
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.min.y, 0.0, None, false)?
            .curve;
        let crv_ivl0 = rail_crv0.natural_interval();
        let rail_crv1 = surface
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.max.y, 0.0, None, false)?
            .curve;
        let crv_ivl1 = rail_crv1.natural_interval();

        Ok(FilletGeomParts {
            surface,
            rails: [rail_crv0, rail_crv1],
            rail_intervals: [Some(crv_ivl0), Some(crv_ivl1)],
            center_line: None,
        })
    }

    /// Exact closed-form solid volume directly under this corner patch (bounded laterally by the
    /// vertical planes through `(P, V_1)` and `(P, V_2)` and the cylinder `Cr`):
    /// `(1 / 3) R (r (R - r) tan(theta_0 / 2) + (1 / 2) r^2 theta_0)`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `half_turn_cos` is degenerate.
    pub fn patch_volume_delta(&self) -> Result<f64> {
        let ch = self.half_turn_cos();
        if ch <= MIN_HALF_TURN_COS {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "degenerate half-turn cosine",
            ));
        }
        let sh = (1.0 - ch * ch).max(0.0).sqrt();
        let theta_0 = 2.0 * det::acos(ch.clamp(-1.0, 1.0));
        let r = self.corner_radius;
        let big_r = self.round_radius;
        let base_area = r * (big_r - r) * (sh / ch) + 0.5 * r * r * theta_0;
        Ok(big_r * base_area / 3.0)
    }

    /// Exact closed-form total solid volume added in the virtual sharp-corner kite `V_0 Q_1 P Q_2`
    /// (the corner patch plus the two slanted ends of the flanking `R`-cylinders past `Q_1`, `Q_2`):
    /// `(1 / 3) R ((R^2 - r^2) tan(theta_0 / 2) + (1 / 2) r^2 theta_0)`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `half_turn_cos` is degenerate.
    pub fn corner_volume_delta(&self) -> Result<f64> {
        let ch = self.half_turn_cos();
        if ch <= MIN_HALF_TURN_COS {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "degenerate half-turn cosine",
            ));
        }
        let sh = (1.0 - ch * ch).max(0.0).sqrt();
        let theta_0 = 2.0 * det::acos(ch.clamp(-1.0, 1.0));
        let r = self.corner_radius;
        let big_r = self.round_radius;
        Ok(big_r * ((big_r * big_r - r * r) * (sh / ch) + 0.5 * r * r * theta_0) / 3.0)
    }
}

/// Active tight-corner corner bridge detected during corner classification: links a tight
/// same-convexity vertical cylinder solver (`bridge_solver`, radius `r < R`) to its two flanking
/// planar-wall round solvers (`flank_solvers`, radius `R`) across their shared `base_face`, with
/// geometric room proved on `base_face`, both flanking edges, both vertical seam edges, and the
/// corner cylinder.
#[derive(Debug, Clone)]
pub struct TightCornerBridge {
    /// Exact corner geometry (`wall_normals[0]` at `vertices[0]`, `wall_normals[1]` at `vertices[1]`).
    pub spec: TightCornerSpec,
    /// Solver on the tight vertical cylinder / base arc edge.
    pub bridge_solver: FilletSolverId,
    /// Flanking straight-edge solvers `[s_0, s_1]` at `[vertices[0], vertices[1]]`.
    pub flank_solvers: [FilletSolverId; 2],
    /// Target vertices `[v_start, v_end]` of the tight cylinder arc edge.
    pub vertices: [VertexId; 2],
    /// Flanking straight edges `[fe_0, fe_1]` in `target`.
    pub flank_edges: [EdgeId; 2],
    /// Exact straight lengths of `flank_edges` (for cross-bridge room checks on shared edges).
    pub flank_edge_lengths: [f64; 2],
    /// Shared base plane face in `target`.
    pub base_face: FaceId,
    /// Vertical corner cylinder face in `target`.
    pub cyl_face: FaceId,
    /// Flanking planar wall faces `[f_wall_0, f_wall_1]` in `target`.
    pub wall_faces: [FaceId; 2],
    /// Whether rail 0 of `bridge_solver` rolls on `base_face` (else rail 1).
    pub base_is_rail0: bool,
    /// For each flanking solver, whether rail 0 rolls on `base_face` (else rail 1).
    pub flank_base_is_rail0: [bool; 2],
    /// Construction tolerance (`approx_tol_3d`).
    pub tol: f64,
}

/// Per-corner state carried on each of the two [`BlendCornerEvent::TightCornerJoin`] corners
/// flanking a [`TightCornerBridge`].
#[derive(Debug, Clone)]
pub struct TightCornerJoin {
    /// Shared tight-corner bridge geometry.
    pub bridge: Arc<TightCornerBridge>,
    /// Which end of the tight cylinder arc this Join sits on (`0` = `vertices[0]`, `1` = `vertices[1]`).
    pub side: usize,
}

impl TightCornerBridge {
    /// Returns [`Self::spec`] oriented so `u = 0` matches `pseudo`'s cylinder rail start vertex.
    #[must_use]
    pub fn oriented_spec(&self, u_reversed: bool) -> TightCornerSpec {
        if !u_reversed {
            return self.spec;
        }
        let [n0, n1] = self.spec.wall_normals;
        TightCornerSpec {
            wall_normals: [n1, n0],
            ..self.spec
        }
    }

    /// Returns [`Self::wall_faces`] oriented so index `0` matches `u = 0` and index `1` matches
    /// `u = 1` on `pseudo`'s cylinder rail.
    #[must_use]
    pub const fn oriented_wall_faces(&self, u_reversed: bool) -> [FaceId; 2] {
        let [w0, w1] = self.wall_faces;
        if u_reversed {
            [w1, w0]
        } else {
            [w0, w1]
        }
    }
}

/// Drops `point` onto `surface`, projecting analytically onto infinite planes so an apex or
/// wall contact outside a trimmed face still yields an exact UV for downstream overflow checks.
fn drop_on_surface(k: &Kernel, surface: &Surface, point: Point3) -> Result<Option<Point2>> {
    if let SurfaceKind::Plane(plane) = surface.kind() {
        return Ok(Some(plane.project_point_to_uv_domain(point)));
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    Ok(dropped.success.then_some(dropped.result_uv))
}

/// Classifies `base` as a [`BlendQuadric`] near `point`, returning `Ok(None)` when the surface
/// is not a clean natural quadric (propagating cancellation / unported errors).
fn classify_base_quadric(
    k: &Kernel,
    base: &Surface,
    point: Point3,
    tol: f64,
) -> Result<Option<BlendQuadric>> {
    let Some(uv) = drop_on_surface(k, base, point)? else {
        return Ok(None);
    };
    match BlendQuadric::from_surface(k, base, uv, tol) {
        Ok(q) if q.kind != QuadricKind::None => Ok(Some(q)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(_) | Err(_) => Ok(None),
    }
}

/// Whether `solver` is a constant circular ball round with equal positive offset magnitude `R`.
fn circular_constant_radius(solver: &FilletSolver) -> Result<Option<(f64, [f64; 2])>> {
    let is_circular = solver.fsg.as_ref().is_some_and(|fsg| {
        fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular
    });
    if !is_circular {
        return Ok(None);
    }
    let (Some(s0), Some(s1)) = (solver.surface(0)?, solver.surface(1)?) else {
        return Ok(None);
    };
    let d0 = s0.surface.offset_distance();
    let d1 = s1.surface.offset_distance();
    let r = d0.abs();
    let tol = solver.approx_tol_3d.max(EFF_ZERO);
    if !(r.is_finite() && r > EFF_ZERO && (d1.abs() - r).abs() <= tol) {
        return Ok(None);
    }
    Ok(Some((r, [d0, d1])))
}

/// Returns the unique edge at `v` shared by `face_a` and `face_b` (the vertical tangent seam
/// between a flanking wall plane and the vertical corner cylinder), or `None` if zero or more
/// than one such edge exists.
fn find_single_seam_edge(
    target: &Brep,
    v: VertexId,
    face_a: FaceId,
    face_b: FaceId,
) -> Result<Option<EdgeId>> {
    let mut found = None;
    for e in vertex::edges(target, v, None)? {
        let Some(prim) = eu1::primary_edgeuse(target, e)? else {
            continue;
        };
        let Some(rad) = eu1::radial(target, prim)? else {
            continue;
        };
        if let (Some(fa), Some(fb)) = (eu1::face(target, prim)?, eu1::face(target, rad)?) {
            if (fa == face_a && fb == face_b) || (fa == face_b && fb == face_a) {
                if found.is_some() {
                    return Ok(None);
                }
                found = Some(e);
            }
        }
    }
    Ok(found)
}

/// Whether `edge_id` is a straight line segment on its own parameter interval (works both
/// before and after `create_smooth_edge_sequence` replaces the curve with a joined chain),
/// returning its chord length when straight.
fn straight_edge_length(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    tol: f64,
) -> Result<Option<f64>> {
    let Some(curve) = edge::curve(target, edge_id)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, edge_id)?;
    let p0 = curve.evaluate_point(k, ivl.min())?;
    let p1 = curve.evaluate_point(k, ivl.max())?;
    let chord = p1 - p0;
    let len = chord.length();
    if len <= tol {
        return Ok(None);
    }
    let dir = chord * (1.0 / len);
    for frac in [0.125, 0.25, 0.5, 0.75, 0.875] {
        let p = curve.evaluate_point(k, ivl.evaluate(frac))?;
        let rel = p - p0;
        let perp = rel - dir * rel.dot(dir);
        if perp.length() > tol {
            return Ok(None);
        }
    }
    Ok(Some(len))
}

/// Whether `point` classifies inside `face`'s trimmed domain (`strictly_inside` requires
/// `PointClassType::Face`, excluding boundary edges/vertices; otherwise any non-`Unknown` hit
/// accepts contacts lying on a trim edge such as `U_i` on the vertical tangent seam).
fn contact_in_face(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    point: Point3,
    strictly_inside: bool,
) -> Result<bool> {
    let zone = face2::tolerance(target, face)?;
    let mut class = PointClassification::new(zone);
    point_3d_classify(
        k,
        target,
        face,
        point,
        zone,
        true,
        &mut class,
        Point3dClassifyOptions::default(),
    )?;
    Ok(if strictly_inside {
        class.point_class() == PointClassType::Face
    } else {
        class.point_class() != PointClassType::Unknown
    })
}

/// Unit tangent direction of `edge_id` leaving vertex `v` into the interior of the edge.
fn edge_tangent_leaving(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    v: VertexId,
) -> Result<Option<Vec3>> {
    let Some(curve) = edge::curve(target, edge_id)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, edge_id)?;
    let (start_v, end_v) = edge::start_end_vertices(target, edge_id)?;
    let (param, sign) = if start_v == Some(v) {
        (ivl.min(), 1.0)
    } else if end_v == Some(v) {
        (ivl.max(), -1.0)
    } else {
        return Ok(None);
    };
    let pv = curve.evaluate(k, param, 1, true, true)?;
    let Some(&deriv) = pv.get(1) else {
        return Ok(None);
    };
    if deriv.length() <= EFF_ZERO {
        return Ok(None);
    }
    Ok(Some((deriv * sign).unitize()?))
}

/// Strict dihedral convexity of a manifold edge bounding solid material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EdgeConvexity {
    /// Material wedge spans more than a half turn (e.g. pocket floor).
    Concave,
    /// Material wedge spans less than a half turn (e.g. box top perimeter).
    Convex,
}

/// Read-only convexity classification on `edge_id` at its midpoint: returns `Some(Concave)`
/// or `Some(Convex)` for a manifold edge bounding solid material with a non-tangent dihedral
/// angle, or `None` for a sheet/wire/tangent edge, without modifying `target`.
fn edge_convexity_readonly(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
) -> Result<Option<EdgeConvexity>> {
    let mut mat_eu = None;
    for u in edge::edgeuses(target, edge_id, None, None)? {
        if !eu1::is_loop_edgeuse(target, u)? {
            continue;
        }
        let Some(shell) = eu1::shell(target, u)? else {
            continue;
        };
        let Some(region) = crate::topology::shell::shell_region(target, shell)? else {
            continue;
        };
        if target.region(region)?.is_void() != 0 {
            continue;
        }
        mat_eu = Some(u);
        break;
    }
    let Some(eu) = mat_eu else {
        return Ok(None);
    };
    let Some(rad) = eu1::radial(target, eu)? else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(target, edge_id)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, edge_id)?;
    let pv = curve.evaluate(k, ivl.evaluate(0.5), 1, true, true)?;
    let (Some(&pt), Some(&raw_tan)) = (pv.first(), pv.get(1)) else {
        return Ok(None);
    };
    if raw_tan.length() <= EFF_ZERO {
        return Ok(None);
    }

    let eval_side = |u: crate::topology::EdgeuseId| -> Result<Option<(Vec3, Vec3)>> {
        let Some(f) = eu1::face(target, u)? else {
            return Ok(None);
        };
        let Some(fu) = eu1::faceuse(target, u)? else {
            return Ok(None);
        };
        let Some(surf) = face2::surface(target, f)? else {
            return Ok(None);
        };
        let Some(uv) = drop_on_surface(k, surf, pt)? else {
            return Ok(None);
        };
        let mut normal = surf.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        if target.faceuse(fu)?.orientation == OrientType::Opposite {
            normal = -normal;
        }
        let tan = if eu1::orientation(target, u)? == OrientType::Opposite {
            -raw_tan
        } else {
            raw_tan
        };
        let binormal = normal.cross(tan);
        if normal.length() <= EFF_ZERO || binormal.length() <= EFF_ZERO {
            return Ok(None);
        }
        Ok(Some((normal.unitize()?, binormal.unitize()?)))
    };

    let (Some((n1, b1)), Some((n2, b2))) = (eval_side(eu)?, eval_side(rad)?) else {
        return Ok(None);
    };
    let first_dot = n2.dot(b1);
    let second_dot = n1.dot(b2);
    if !first_dot.is_finite() || !second_dot.is_finite() {
        return Ok(None);
    }
    if first_dot < -EFF_ZERO && second_dot < -EFF_ZERO {
        Ok(Some(EdgeConvexity::Concave))
    } else if first_dot > EFF_ZERO && second_dot > EFF_ZERO {
        Ok(Some(EdgeConvexity::Convex))
    } else {
        Ok(None)
    }
}

/// Detects whether `bridge_solver_id` qualifies as a tight-corner bridge (concave-over-concave
/// or convex-over-convex) flanked at both ends by same-radius, same-convexity constant circular
/// planar-wall rounds on the shared base plane, derives its exact corner geometry directly from
/// the four actual faces, and proves single-corner geometric room (`P` strictly inside
/// `base_face`, `setback` inside both flanking edges, `U_i` inside both vertical seam edges and
/// wall faces, and the top arc midpoint inside `cyl_face`).
///
/// `incident` returns all live solvers incident to a target vertex as `(id, is_const_circular,
/// solver_ref)`. Any vertex with other than one non-bridge solver, or with a non-constant-circular
/// solver, is cleanly declined (`Ok(None)`).
///
/// # Errors
///
/// Cancellation, unported operations, or topology query failures.
pub fn detect_bridge_for_solver<'s>(
    k: &Kernel,
    target: &mut Brep,
    bridge_solver_id: FilletSolverId,
    bridge_solver: &FilletSolver,
    incident: &dyn Fn(VertexId) -> Vec<(FilletSolverId, bool, &'s FilletSolver)>,
) -> Result<Option<TightCornerBridge>> {
    let Some((big_r, [d0, d1])) = circular_constant_radius(bridge_solver)? else {
        return Ok(None);
    };
    let tol = bridge_solver
        .approx_tol_3d
        .max(target.tolerance())
        .max(1e-6);
    let (Some(eu0), Some(eu1)) = (bridge_solver.edgeuse(0)?, bridge_solver.edgeuse(1)?) else {
        return Ok(None);
    };
    let Some(e_m) = eu1::edge(target, eu0)? else {
        return Ok(None);
    };
    let (Some(v_start), Some(v_end)) = edge::start_end_vertices(target, e_m)? else {
        return Ok(None);
    };
    if v_start == v_end {
        return Ok(None);
    }
    let (Some(f0), Some(f1)) = (eu1::face(target, eu0)?, eu1::face(target, eu1)?) else {
        return Ok(None);
    };
    if f0 == f1 {
        return Ok(None);
    }
    let Some(curve_m) = edge::curve(target, e_m)? else {
        return Ok(None);
    };
    let ivl_m = edge::interval(target, e_m)?;
    let mid_pt = curve_m.evaluate_point(k, ivl_m.evaluate(0.5))?;
    let (Some(srf0), Some(srf1)) = (bridge_solver.surface(0)?, bridge_solver.surface(1)?) else {
        return Ok(None);
    };
    let (Some(q0), Some(q1)) = (
        classify_base_quadric(k, srf0.surface.base_surface(), mid_pt, tol)?,
        classify_base_quadric(k, srf1.surface.base_surface(), mid_pt, tol)?,
    ) else {
        return Ok(None);
    };

    let (base_is_rail0, q_base, d_base, f_base, q_cyl, d_cyl, f_cyl) = match (q0.kind, q1.kind) {
        (QuadricKind::Plane, QuadricKind::Cylinder) => (true, q0, d0, f0, q1, d1, f1),
        (QuadricKind::Cylinder, QuadricKind::Plane) => (false, q1, d1, f1, q0, d0, f0),
        _ => return Ok(None),
    };

    // Strictly tighter than R: equal-radius r == R stays on #2403 ClosedPointBall.
    let r = q_cyl.radius;
    if !(r > EFF_ZERO && r < big_r - tol) {
        return Ok(None);
    }
    let Some(convexity) = edge_convexity_readonly(k, target, e_m)? else {
        return Ok(None);
    };

    // Ball-side normals align with each solver surface's offset sign (into air on concave
    // pocket floors; into material on convex outer top/bottom faces).
    let base_normal_hint = (q_base.dir * d_base.signum()).unitize()?;
    let cyl_axis = q_cyl.dir.unitize()?;
    if cyl_axis.dot(base_normal_hint).abs() < 1.0 - ORTHO_TOL {
        return Ok(None);
    }
    let axis_origin_hint =
        q_cyl.point - base_normal_hint * (q_cyl.point - q_base.point).dot(base_normal_hint);

    // Ball must sit on the inside of the r-cylinder (excludes mixed-convexity boss/rim tori,
    // whose ball rolls outside on radius r + R).
    let n_cyl_ball = (q_cyl.normal(mid_pt) * d_cyl.signum()).unitize()?;
    let radial_in = (axis_origin_hint - mid_pt)
        - base_normal_hint * (axis_origin_hint - mid_pt).dot(base_normal_hint);
    if (radial_in.length() - r).abs() > 10.0 * tol || radial_in.dot(n_cyl_ball) <= 0.0 {
        return Ok(None);
    }

    // Inspect both flanking corners at v_start (side 0) and v_end (side 1).
    let mut flank_solvers_opt: [Option<FilletSolverId>; 2] = [None, None];
    let mut wall_faces_opt: [Option<FaceId>; 2] = [None, None];
    let mut wall_normals_arr = [Vec3::ZERO; 2];
    let mut flank_base_flags = [false; 2];
    let mut flank_edges_opt: [Option<EdgeId>; 2] = [None, None];
    let mut flank_lengths = [0.0_f64; 2];
    let mut seam_edges_opt: [Option<EdgeId>; 2] = [None, None];
    let mut seam_lengths = [0.0_f64; 2];

    for (side, v_i) in [v_start, v_end].into_iter().enumerate() {
        let mut others = incident(v_i)
            .into_iter()
            .filter(|(sid, _, _)| *sid != bridge_solver_id);
        let Some((flank_id, is_const_circ, flank_solver)) = others.next() else {
            return Ok(None);
        };
        if others.next().is_some() || !is_const_circ {
            return Ok(None);
        }
        let Some((flank_r, [fd0, fd1])) = circular_constant_radius(flank_solver)? else {
            return Ok(None);
        };
        if (flank_r - big_r).abs() > tol {
            return Ok(None);
        }
        let (Some(feu0), Some(feu1)) = (flank_solver.edgeuse(0)?, flank_solver.edgeuse(1)?) else {
            return Ok(None);
        };
        let Some(e_i) = eu1::edge(target, feu0)? else {
            return Ok(None);
        };
        if e_i == e_m || edge_convexity_readonly(k, target, e_i)? != Some(convexity) {
            return Ok(None);
        }
        let Some(flank_len) = straight_edge_length(k, target, e_i, 10.0 * tol)? else {
            return Ok(None);
        };
        let (Some(ff0), Some(ff1)) = (eu1::face(target, feu0)?, eu1::face(target, feu1)?) else {
            return Ok(None);
        };
        let (flank_base_is_rail0, f_wall, wall_rail, d_wall) = if ff0 == f_base {
            (true, ff1, 1_usize, fd1)
        } else if ff1 == f_base {
            (false, ff0, 0_usize, fd0)
        } else {
            return Ok(None);
        };
        if f_wall == f_base || f_wall == f_cyl {
            return Ok(None);
        }
        let Some(seam_e) = find_single_seam_edge(target, v_i, f_wall, f_cyl)? else {
            return Ok(None);
        };
        let Some(seam_len) = straight_edge_length(k, target, seam_e, 10.0 * tol)? else {
            return Ok(None);
        };
        let Some(wall_srf) = flank_solver.surface(wall_rail)? else {
            return Ok(None);
        };
        let v_pt = vertex::point(target, v_i)?;
        let Some(q_wall) = classify_base_quadric(k, wall_srf.surface.base_surface(), v_pt, tol)?
        else {
            return Ok(None);
        };
        if q_wall.kind != QuadricKind::Plane {
            return Ok(None);
        }
        let n_wall = (q_wall.dir * d_wall.signum()).unitize()?;
        if n_wall.dot(base_normal_hint).abs() > ORTHO_TOL {
            return Ok(None);
        }
        // Wall plane must meet the cylinder tangentially at v_i.
        let expected_v = axis_origin_hint - n_wall * r;
        if expected_v.distance(v_pt) > 10.0 * tol {
            return Ok(None);
        }
        if let Some(slot) = flank_solvers_opt.get_mut(side) {
            *slot = Some(flank_id);
        }
        if let Some(slot) = wall_faces_opt.get_mut(side) {
            *slot = Some(f_wall);
        }
        if let Some(slot) = wall_normals_arr.get_mut(side) {
            *slot = n_wall;
        }
        if let Some(slot) = flank_base_flags.get_mut(side) {
            *slot = flank_base_is_rail0;
        }
        if let Some(slot) = flank_edges_opt.get_mut(side) {
            *slot = Some(e_i);
        }
        if let Some(slot) = flank_lengths.get_mut(side) {
            *slot = flank_len;
        }
        if let Some(slot) = seam_edges_opt.get_mut(side) {
            *slot = Some(seam_e);
        }
        if let Some(slot) = seam_lengths.get_mut(side) {
            *slot = seam_len;
        }
    }

    let (
        [Some(fs0), Some(fs1)],
        [Some(wf0), Some(wf1)],
        [Some(fe0), Some(fe1)],
        [Some(se0), Some(se1)],
    ) = (
        flank_solvers_opt,
        wall_faces_opt,
        flank_edges_opt,
        seam_edges_opt,
    )
    else {
        return Ok(None);
    };

    // Derive the exact corner geometry directly from the four actual target face surfaces.
    let (Some(base_surf), Some(cyl_surf), Some(w0_surf), Some(w1_surf)) = (
        face2::surface(target, f_base)?,
        face2::surface(target, f_cyl)?,
        face2::surface(target, wf0)?,
        face2::surface(target, wf1)?,
    ) else {
        return Ok(None);
    };
    let (spec, _v_sharp, p_apex) = match TightCornerSpec::derive_from_supports(
        k,
        base_surf,
        cyl_surf,
        [w0_surf, w1_surf],
        big_r,
        base_normal_hint,
        wall_normals_arr,
        tol,
    ) {
        Ok(derived) => derived,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };

    // Arc must lie on the minor corner side (V_0 side of O_r, never a reflex > 180 deg arc).
    let bisector = spec.bisector()?;
    if (mid_pt - spec.axis_origin).dot(bisector) >= 0.0 {
        return Ok(None);
    }

    // Room proof 1: both flanking straight edges leave v_start / v_end outward along walls
    // W1, W2 and have strictly more length than the base apex overhang `(R - r) tan(theta_0 / 2)`.
    let setback = spec.base_setback_from_tangent()?;
    if !(setback.is_finite() && setback > EFF_ZERO) {
        return Ok(None);
    }
    let [t0, t1] = spec.flanking_wall_tangents()?;
    for (((e_i, len_i), v_i), t_i) in [(fe0, flank_lengths[0]), (fe1, flank_lengths[1])]
        .into_iter()
        .zip([v_start, v_end])
        .zip([t0, t1])
    {
        if setback >= len_i - tol {
            return Ok(None);
        }
        let Some(dir) = edge_tangent_leaving(k, target, e_i, v_i)? else {
            return Ok(None);
        };
        if dir.dot(t_i) < 1.0 - 1.0e-3 {
            return Ok(None);
        }
    }

    // Room proof 2: both vertical wall-cylinder seam edges leave v_start / v_end along
    // `+base_normal` and have strictly more length than `R`, keeping `U_0` and `U_1` inside
    // the walls and corner cylinder.
    let [u0, u1] = spec.wall_rail_ends();
    for ((((se_i, s_len), v_i), f_wall), u_i) in [(se0, seam_lengths[0]), (se1, seam_lengths[1])]
        .into_iter()
        .zip([v_start, v_end])
        .zip([wf0, wf1])
        .zip([u0, u1])
    {
        if big_r >= s_len - tol {
            return Ok(None);
        }
        let Some(dir) = edge_tangent_leaving(k, target, se_i, v_i)? else {
            return Ok(None);
        };
        if dir.dot(spec.base_normal) < 1.0 - 1.0e-3 {
            return Ok(None);
        }
        if !contact_in_face(k, target, f_wall, u_i, false)? {
            return Ok(None);
        }
    }

    // Room proof 3: the floor apex `P` lies strictly inside the trimmed base face `f_base`,
    // and the top arc midpoint lies inside the trimmed corner cylinder `f_cyl`.
    if !contact_in_face(k, target, f_base, p_apex, true)? {
        return Ok(None);
    }
    let top_arc_mid =
        spec.axis_origin - bisector * spec.corner_radius + spec.base_normal * spec.round_radius;
    if !contact_in_face(k, target, f_cyl, top_arc_mid, false)? {
        return Ok(None);
    }

    Ok(Some(TightCornerBridge {
        spec,
        bridge_solver: bridge_solver_id,
        flank_solvers: [fs0, fs1],
        vertices: [v_start, v_end],
        flank_edges: [fe0, fe1],
        flank_edge_lengths: flank_lengths,
        base_face: f_base,
        cyl_face: f_cyl,
        wall_faces: [wf0, wf1],
        base_is_rail0,
        flank_base_is_rail0: flank_base_flags,
        tol,
    }))
}

/// Session-level corner classification pass (called at the end of `create_corners`):
/// identifies every tight-corner bridge whose two endpoint vertices already classified as
/// [`BlendCornerEvent::Join`], proves single-corner and cross-bridge room (ensuring combined
/// setbacks on any shared flanking edge stay strictly below that edge's length), and upgrades
/// both endpoint corners to [`BlendCornerEvent::TightCornerJoin`].
///
/// # Errors
///
/// Cancellation, unported operations, or topology query failures.
pub fn classify_tight_corners<'s>(
    k: &Kernel,
    target: &mut Brep,
    live_solvers: &[(FilletSolverId, bool, &'s FilletSolver)],
    corners: &mut [FilletCorner],
) -> Result<()> {
    // Map each target vertex that currently holds an ordinary Join corner to its corner index.
    let mut join_corner_at: BTreeMap<VertexId, usize> = BTreeMap::new();
    for (idx, corner) in corners.iter().enumerate() {
        if corner
            .blend
            .is_some_and(|b| b.event == BlendCornerEvent::Join)
        {
            if let Some(v) = corner.filleted_vertex() {
                join_corner_at.insert(v, idx);
            }
        }
    }
    if join_corner_at.is_empty() {
        return Ok(());
    }

    // Build vertex -> live solvers adjacency for constant-circular incidence checks.
    let mut vertex_solvers: BTreeMap<VertexId, Vec<(FilletSolverId, bool, &'s FilletSolver)>> =
        BTreeMap::new();
    let mut candidates = Vec::new();
    for &(sid, is_const_circ, solver) in live_solvers {
        let Some(eu0) = solver.edgeuse(0)? else {
            continue;
        };
        let Some(edge_id) = eu1::edge(target, eu0)? else {
            continue;
        };
        let (sv, ev) = edge::start_end_vertices(target, edge_id)?;
        for v in [sv, ev].into_iter().flatten() {
            let entry = vertex_solvers.entry(v).or_default();
            if !entry.iter().any(|(existing, _, _)| *existing == sid) {
                entry.push((sid, is_const_circ, solver));
            }
        }
        if is_const_circ {
            if let (Some(v0), Some(v1)) = (sv, ev) {
                if join_corner_at.contains_key(&v0) && join_corner_at.contains_key(&v1) {
                    candidates.push((sid, solver));
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }

    let incident = |v: VertexId| -> Vec<(FilletSolverId, bool, &'s FilletSolver)> {
        vertex_solvers.get(&v).cloned().unwrap_or_default()
    };

    let mut found: Vec<TightCornerBridge> = Vec::new();
    for (sid, solver) in candidates {
        if let Some(bridge) = detect_bridge_for_solver(k, target, sid, solver, &incident)? {
            found.push(bridge);
        }
    }
    if found.is_empty() {
        return Ok(());
    }

    // Cross-bridge room proof: when two tight corners share a flanking straight edge, the sum
    // of their base-apex setbacks must stay strictly below that edge's length.
    let mut edge_demand: BTreeMap<EdgeId, (f64, f64, f64)> = BTreeMap::new();
    for bridge in &found {
        let setback = bridge.spec.base_setback_from_tangent()?;
        for (&fe, &len) in bridge.flank_edges.iter().zip(&bridge.flank_edge_lengths) {
            let entry = edge_demand.entry(fe).or_insert((0.0, len, bridge.tol));
            entry.0 += setback;
            entry.1 = entry.1.min(len);
            entry.2 = entry.2.max(bridge.tol);
        }
    }
    let overcrowded: BTreeSet<EdgeId> = edge_demand
        .into_iter()
        .filter_map(|(fe, (sum, len, tol))| (sum >= len - tol).then_some(fe))
        .collect();

    for bridge in found {
        if bridge.flank_edges.iter().any(|fe| overcrowded.contains(fe)) {
            continue;
        }
        let [v0, v1] = bridge.vertices;
        let (Some(&c0), Some(&c1)) = (join_corner_at.get(&v0), join_corner_at.get(&v1)) else {
            continue;
        };
        if c0 == c1 {
            continue;
        }
        let shared = Arc::new(bridge);
        for (side, corner_idx) in [(0_usize, c0), (1_usize, c1)] {
            if let Some(corner) = corners.get_mut(corner_idx) {
                corner.blend = Some(BlendCorner {
                    event: BlendCornerEvent::TightCornerJoin,
                    turn: BlendTurn::Mitre,
                    end: BlendEnd::OnEndFace,
                });
                corner.tight_corner = Some(TightCornerJoin {
                    bridge: Arc::clone(&shared),
                    side,
                });
            }
        }
    }
    Ok(())
}

/// Computes the exact parameter of `point` along `edge_id`'s curve (analytically along the
/// infinite line when linear, else via `drop_point`).
fn side_edge_param(k: &Kernel, target: &Brep, edge_id: EdgeId, point: Point3) -> Result<f64> {
    let curve = edge::curve(target, edge_id)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "side edge without curve"))?;
    let ivl = edge::interval(target, edge_id)?;
    let p_a = curve.evaluate_point(k, ivl.min())?;
    let p_b = curve.evaluate_point(k, ivl.max())?;
    let ab = p_b - p_a;
    let len2 = ab.dot(ab);
    if len2 > EFF_ZERO && curve.is_line(k, 10, 1e-6)?.is_some() {
        let frac = (point - p_a).dot(ab) / len2;
        return Ok(ivl.min() + (ivl.max() - ivl.min()) * frac);
    }
    let dropped = curve.drop_point(
        k,
        &ivl,
        point,
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    if dropped.success {
        Ok(dropped.parameter)
    } else {
        Ok(ivl.min())
    }
}

/// Stage 8 hook: places the Join corner's wall vertex at `U_i = V_i + R n_F`, its floor vertex
/// at the exact floor apex `P`, and stores the orthogonal `V_i` section `TsectPnt` on the
/// flanking `R`-cylinder's vertex uses (so the cylinder surface spans all the way to `V_i`
/// while its floor rail trims at `P`).
///
/// Returns `Ok(true)` if the Join corner matched and was populated, `Ok(false)` to let the
/// standard vertex calculator run.
///
/// # Errors
///
/// Topology/geometry lookup errors or surface projection failures.
pub fn set_bridge_join_vertices(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    bridge: &TightCornerBridge,
    side: usize,
    bridge_solver: &FilletSolver,
    flank_solver: &FilletSolver,
) -> Result<bool> {
    let mut v_wall = None;
    let mut side_eu = None;
    let mut v_floor = None;
    for &fv in &corner.vertices {
        let rec = pseudo.fillet_vertex(fv)?;
        match (
            rec.fillet_vertex_type(),
            rec.point_classification().object(),
        ) {
            (FilletVertexType::RailXEdgeuse, Some(EntityRef::Edgeuse(eu))) => {
                v_wall = Some(fv);
                side_eu = Some(eu);
            }
            (FilletVertexType::Mate, Some(EntityRef::Face(face))) if face == bridge.base_face => {
                v_floor = Some(fv);
            }
            _ => {}
        }
    }
    let (Some(v_wall), Some(side_eu), Some(v_floor)) = (v_wall, side_eu, v_floor) else {
        return Ok(false);
    };

    let [u0, u1] = bridge.spec.wall_rail_ends();
    let [q0, q1] = bridge.spec.flanking_base_contacts();
    let [flank_floor0, flank_floor1] = bridge.flank_base_is_rail0;
    let (u_pt, q_floor, flank_base_is_rail0) = match side {
        0 => (u0, q0, flank_floor0),
        1 => (u1, q1, flank_floor1),
        _ => return Ok(false),
    };
    let p_apex = bridge.spec.base_apex()?;

    // 1. Wall vertex U_i on vertical tangent side edge.
    let side_edge = eu1::edge(target, side_eu)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "side edgeuse without edge"))?;
    let t_u = side_edge_param(k, target, side_edge, u_pt)?;
    pseudo.set_vertex_point(v_wall, u_pt)?;
    {
        let fv_mut = pseudo.fillet_vertex_mut(v_wall)?;
        fv_mut.set_original_t_param(t_u);
        fv_mut.set_status(FilStatus::Processed);
    }

    // 2. Floor vertex at exact floor apex P.
    let floor_surface = face2::surface(target, bridge.base_face)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "floor face without surface"))?;
    let uv_floor_p = drop_on_surface(k, floor_surface, p_apex)?.ok_or_else(|| {
        SolidError::invalid_input(OP_BRIDGE, "floor apex did not project onto floor surface")
    })?;
    pseudo.set_vertex_point(v_floor, p_apex)?;
    {
        let fv_mut = pseudo.fillet_vertex_mut(v_floor)?;
        fv_mut.set_original_uv(uv_floor_p);
        fv_mut.set_status(FilStatus::Processed);
    }

    // 3. Orthogonal V_i section TsectPnt on flank_solver's vertex uses (so its cylinder spans
    //    fully to V_i / U_i while its floor rail trims at P).
    let flank_geom = flank_solver.first_fillet_geom()?;
    let flank_floor_rail = usize::from(!flank_base_is_rail0);
    let flank_wall_rail = 1 - flank_floor_rail;
    let flank_wall_base = flank_solver
        .surface(flank_wall_rail)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "flank solver missing wall surface"))?
        .surface
        .base_surface();
    let flank_floor_base = flank_solver
        .surface(flank_floor_rail)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "flank solver missing floor surface"))?
        .surface
        .base_surface();
    let uv_wall_u = drop_on_surface(k, flank_wall_base, u_pt)?.ok_or_else(|| {
        SolidError::invalid_input(OP_BRIDGE, "wall rail end did not project onto wall surface")
    })?;
    let uv_floor_q = drop_on_surface(k, flank_floor_base, q_floor)?.ok_or_else(|| {
        SolidError::invalid_input(
            OP_BRIDGE,
            "flanking floor contact did not project onto floor surface",
        )
    })?;
    let mut flank_tsect = TsectPnt::new();
    let (f_first, f_second) = if flank_base_is_rail0 {
        (uv_floor_q, uv_wall_u)
    } else {
        (uv_wall_u, uv_floor_q)
    };
    *flank_tsect.uv_pos_mut(SrfIndex::First) = f_first;
    *flank_tsect.uv_pos_mut(SrfIndex::Second) = f_second;
    for v in [v_wall, v_floor] {
        if let Some(vu) = pseudo.vu_at_rail_end(v, Some(flank_geom), None, None)? {
            pseudo.fillet_vertexuse_mut(vu)?.set_tsect_pnt(&flank_tsect);
        }
    }

    // 4. Clean TsectPnt on bridge_solver's vertex uses as well.
    let bridge_geom = bridge_solver.first_fillet_geom()?;
    let bridge_cyl_rail = usize::from(bridge.base_is_rail0);
    let bridge_cyl_base = bridge_solver
        .surface(bridge_cyl_rail)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "bridge solver missing cyl surface"))?
        .surface
        .base_surface();
    if let Some(uv_cyl_u) = drop_on_surface(k, bridge_cyl_base, u_pt)? {
        let mut bridge_tsect = TsectPnt::new();
        let (b_first, b_second) = if bridge.base_is_rail0 {
            (uv_floor_p, uv_cyl_u)
        } else {
            (uv_cyl_u, uv_floor_p)
        };
        *bridge_tsect.uv_pos_mut(SrfIndex::First) = b_first;
        *bridge_tsect.uv_pos_mut(SrfIndex::Second) = b_second;
        for v in [v_wall, v_floor] {
            if let Some(vu) = pseudo.vu_at_rail_end(v, Some(bridge_geom), None, None)? {
                pseudo
                    .fillet_vertexuse_mut(vu)?
                    .set_tsect_pnt(&bridge_tsect);
            }
        }
    }

    Ok(true)
}

/// Determines whether `bridge_solver`'s cylinder rail in `pseudo` runs from `vertices[1]` to
/// `vertices[0]` (so `u = 0` on the tight-corner patch aligns with the rail's start vertex).
fn bridge_u_reversed(
    pseudo: &FilletBrep,
    bridge: &TightCornerBridge,
    bridge_solver: &FilletSolver,
) -> Result<bool> {
    let bridge_geom = bridge_solver.first_fillet_geom()?;
    let cyl_rail = usize::from(bridge.base_is_rail0);
    let rail_edge = pseudo
        .geom(bridge_geom)?
        .rail(cyl_rail)
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "bridge geometry missing cyl rail"))?;
    let prim = eu1::primary_edgeuse(pseudo.brep(), rail_edge)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "bridge rail missing primary eu"))?;
    let vu0 =
        pseudo.brep().edgeuse(prim)?.vertexuse.ok_or_else(|| {
            SolidError::invalid_input(OP_BRIDGE, "bridge rail eu missing vertexuse")
        })?;
    let v0 = crate::topology::vertexuse::vertex(pseudo.brep(), vu0)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "bridge rail vu missing vertex"))?;
    let p0 = pseudo.vertex_point(v0)?;
    let [u0, u1] = bridge.spec.wall_rail_ends();
    Ok(p0.distance(u1) < p0.distance(u0))
}

/// Corner-kind Stage 8 dispatch for [`BlendCornerEvent::TightCornerJoin`]: places the corner's
/// wall vertex at `U_i = V_i + R n_F`, its base vertex at the exact sharp-corner apex `P`, and
/// stores the orthogonal `V_i` section `TsectPnt` on the flanking `R`-cylinder's vertex uses.
///
/// # Errors
///
/// Missing corner state, missing live solvers, or topology/geometry lookup failures.
pub fn place_tight_corner_vertices(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    solvers: &impl BallSolvers,
) -> Result<()> {
    let tc = corner.tight_corner.as_ref().ok_or_else(|| {
        SolidError::invalid_input(OP_BRIDGE, "tight-corner join missing bridge state")
    })?;
    let bridge = &tc.bridge;
    let side = tc.side;
    let [flank0, flank1] = bridge.flank_solvers;
    let flank_id = if side == 0 { flank0 } else { flank1 };
    let bridge_solver = solvers.solver(bridge.bridge_solver)?;
    let flank_solver = solvers.solver(flank_id)?;
    if !set_bridge_join_vertices(
        k,
        target,
        pseudo,
        corner,
        bridge,
        side,
        bridge_solver,
        flank_solver,
    )? {
        return Err(SolidError::invalid_input(
            OP_BRIDGE,
            "tight-corner join topology did not match expected wall and base vertices",
        ));
    }
    Ok(())
}

/// Stage 10 hook: builds the exact `3 x 3` rational biquadratic [`FilletGeomParts`] directly
/// from the four actual target support faces (`base`, `cylinder`, `walls`), attaching
/// [`crate::surface::procedural_blend::corner::CornerDefinition::TightCorner`] (bound `0`),
/// and stores them into `bridge_solver`'s first fillet geometry.
///
/// # Errors
///
/// Those of geometry lookup, support derivation, patch construction, and [`store_parts`].
pub fn build_bridge_solver_geom(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    bridge: &TightCornerBridge,
    bridge_solver: &FilletSolver,
) -> Result<()> {
    let u_reversed = bridge_u_reversed(pseudo, bridge, bridge_solver)?;
    let oriented = bridge.oriented_spec(u_reversed);
    let [wf0, wf1] = bridge.oriented_wall_faces(u_reversed);
    let base_surf = face2::surface(target, bridge.base_face)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "base face without surface"))?;
    let cyl_surf = face2::surface(target, bridge.cyl_face)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "cylinder face without surface"))?;
    let w0_surf = face2::surface(target, wf0)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "wall 0 face without surface"))?;
    let w1_surf = face2::surface(target, wf1)?
        .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "wall 1 face without surface"))?;

    let parts = oriented.build_fillet_geom_parts(
        k,
        base_surf,
        cyl_surf,
        [w0_surf, w1_surf],
        bridge.base_is_rail0,
        bridge.tol,
    )?;
    store_parts(bridge_solver, pseudo, None, parts)
}

/// Corner-kind Stage 15 dispatch for [`BlendCornerEvent::TightCornerJoin`]: sets the exact 3D
/// rational quadratic elliptical seam curve and exact 2D UV trim curves (linear iso-`u` on the
/// tight-corner patch, rational cubic on the flanking `R`-cylinder) on the Join corner's
/// `CrossSection` edge, and marks it `Precomputed`.
///
/// # Errors
///
/// Missing corner state, missing live solvers, or exact curve / UV lift failures.
pub fn tight_corner_edge_geom(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    solvers: &impl BallSolvers,
) -> Result<()> {
    let tc = corner.tight_corner.as_ref().ok_or_else(|| {
        SolidError::invalid_input(OP_BRIDGE, "tight-corner join missing bridge state")
    })?;
    let bridge = &tc.bridge;
    let side = tc.side;
    let [flank0, flank1] = bridge.flank_solvers;
    let flank_id = if side == 0 { flank0 } else { flank1 };
    let bridge_solver = solvers.solver(bridge.bridge_solver)?;
    let flank_solver = solvers.solver(flank_id)?;
    if !build_bridge_join_edge(k, pseudo, corner, bridge, side, bridge_solver, flank_solver)? {
        return Err(SolidError::invalid_input(
            OP_BRIDGE,
            "tight-corner join missing cross-section seam edge",
        ));
    }
    Ok(())
}

/// Stage 15 helper: sets the exact 3D rational quadratic elliptical seam curve and exact 2D UV
/// trim curves (linear iso-`u` on the tight-corner patch, rational cubic on the flanking
/// `R`-cylinder) on the Join corner's `CrossSection` edge, and marks it `Precomputed`.
///
/// # Errors
///
/// Those of topology/surface lookup, exact curve construction, or UV lifting failure.
pub fn build_bridge_join_edge(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    bridge: &TightCornerBridge,
    side: usize,
    bridge_solver: &FilletSolver,
    flank_solver: &FilletSolver,
) -> Result<bool> {
    let u_reversed = bridge_u_reversed(pseudo, bridge, bridge_solver)?;
    let bridge_geom = bridge_solver.first_fillet_geom()?;
    let flank_geom = flank_solver.first_fillet_geom()?;

    let mut handled = false;
    for &section in &corner.edges {
        if pseudo.fillet_edge(section)?.fillet_edge_type() != FilletEdgeType::CrossSection
            || pseudo.brep().edge(section)?.curve.is_some()
        {
            continue;
        }
        let start = edge::vertex(pseudo.brep(), section)?
            .ok_or_else(|| SolidError::invalid_input(OP_BRIDGE, "join section missing start"))?;
        let from_wall_to_floor =
            pseudo.fillet_vertex(start)?.fillet_vertex_type() == FilletVertexType::RailXEdgeuse;

        let prim = eu1::primary_edgeuse(pseudo.brep(), section)?.ok_or_else(|| {
            SolidError::invalid_input(OP_BRIDGE, "join section missing primary edgeuse")
        })?;
        let mate = eu1::mate(pseudo.brep(), prim)?.ok_or_else(|| {
            SolidError::invalid_input(OP_BRIDGE, "join section missing mate edgeuse")
        })?;
        let g_prim = pseudo.fillet_edgeuse(prim)?.fillet_geom();
        let g_mate = pseudo.fillet_edgeuse(mate)?.fillet_geom();
        let (eu_bridge, eu_flank) = if g_prim == Some(bridge_geom) && g_mate == Some(flank_geom) {
            (prim, mate)
        } else if g_prim == Some(flank_geom) && g_mate == Some(bridge_geom) {
            (mate, prim)
        } else {
            continue;
        };

        let curve_3d = Curve::from(bridge.spec.seam_curve(side, from_wall_to_floor)?);
        let patch_side = if u_reversed { 1 - side } else { side };
        let oriented = bridge.oriented_spec(u_reversed);
        let uv_bridge = Curve::from(oriented.patch_seam_uv_curve(
            patch_side,
            bridge.base_is_rail0,
            from_wall_to_floor,
        )?);
        let flank_surface = pseudo
            .geom(flank_geom)?
            .fillet_surface(None)?
            .ok_or_else(|| {
                SolidError::invalid_input(OP_BRIDGE, "flanking solver missing fillet surface")
            })?
            .clone();
        let uv_flank =
            TightCornerSpec::cylinder_seam_uv_curve(k, &flank_surface, &curve_3d, bridge.tol)?
                .ok_or_else(|| {
                    SolidError::invalid_input(
                        OP_BRIDGE,
                        "failed to lift exact rational cubic seam UV curve onto flanking cylinder",
                    )
                })?;

        set_edge_curve(pseudo.brep_mut(), section, Some(curve_3d))?;
        pseudo.set_edgeuse_uv_curve(eu_bridge, Some(uv_bridge), true, true)?;
        pseudo
            .geom_mut(bridge_geom)?
            .add_side_fillet_edgeuse(eu_bridge);
        pseudo.set_edgeuse_uv_curve(eu_flank, Some(Curve::from(uv_flank)), true, true)?;
        pseudo
            .geom_mut(flank_geom)?
            .add_side_fillet_edgeuse(eu_flank);
        pseudo
            .fillet_edge_mut(section)?
            .set_fillet_edge_type(FilletEdgeType::Precomputed);
        handled = true;
    }
    Ok(handled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    use crate::surface::surf_of_revolution::SurfOfRevolution;
    use core::f64::consts::PI;

    fn make_spec_angle(theta_0: f64, r: f64, big_r: f64) -> TightCornerSpec {
        // Bisector along (-1, -1, 0) / sqrt(2) -> rotate by +/- theta_0/2 around +z.
        let half = 0.5 * theta_0;
        let n0 = Vec3::new(-det::cos(half), -det::sin(half), 0.0);
        let n1 = Vec3::new(-det::cos(half), det::sin(half), 0.0);
        TightCornerSpec::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(0.0, 0.0, 1.0),
            [n0, n1],
            r,
            big_r,
        )
        .unwrap()
    }

    #[test]
    fn right_angle_17346_points_and_exact_continuity() {
        let k = Kernel::default();
        // #17346 corner at virtual (30, 10, 10): O_r = (28, 8, 10), r = 2, R = 5.
        let spec = TightCornerSpec::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(0.0, 0.0, 1.0),
            [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)],
            2.0,
            5.0,
        )
        .unwrap();

        assert!(
            spec.sharp_corner()
                .unwrap()
                .distance(Point3::new(30.0, 10.0, 10.0))
                < 1e-13
        );
        assert!(
            spec.base_apex()
                .unwrap()
                .distance(Point3::new(25.0, 5.0, 10.0))
                < 1e-13
        );
        let [v0, v1] = spec.wall_contacts();
        assert!(v0.distance(Point3::new(28.0, 10.0, 10.0)) < 1e-13);
        assert!(v1.distance(Point3::new(30.0, 8.0, 10.0)) < 1e-13);
        let [u0, u1] = spec.wall_rail_ends();
        assert!(u0.distance(Point3::new(28.0, 10.0, 15.0)) < 1e-13);
        assert!(u1.distance(Point3::new(30.0, 8.0, 15.0)) < 1e-13);

        let patch = Surface::from(spec.patch().unwrap());

        // 1. Top arc (v = 0) lies on cylinder Cr at z = 15 and meets Cr with exact G1.
        for iu in 0..=20 {
            let u = f64::from(iu) / 20.0;
            let eval = patch
                .evaluate(&k, Point2::new(u, 0.0), 1, 1, EvaluateFlags::default())
                .unwrap();
            let p = eval[0][0];
            assert!((p.z - 15.0).abs() < 1e-13);
            let radial = Vec3::new(p.x - 28.0, p.y - 8.0, 0.0);
            assert!((radial.length() - 2.0).abs() < 1e-13);
            let dv = eval[0][1].unitize().unwrap();
            assert!((dv.dot(Vec3::new(0.0, 0.0, -1.0)) - 1.0).abs() < 1e-13);
        }

        // 2. Both side seams (u = 0, u = 1) lie on flanking R-cylinders and match seam_curve
        //    identically with exact G1 (du strictly along cylinder ruling!).
        let cyl_axes = [
            (Point3::new(28.0, 5.0, 15.0), Vec3::new(-1.0, 0.0, 0.0)),
            (Point3::new(25.0, 8.0, 15.0), Vec3::new(0.0, -1.0, 0.0)),
        ];
        for (side, (u_const, (c_orig, c_dir))) in [(0.0, cyl_axes[0]), (1.0, cyl_axes[1])]
            .into_iter()
            .enumerate()
        {
            let seam = Curve::from(spec.seam_curve(side, true).unwrap());
            for iv in 0..=20 {
                let v = f64::from(iv) / 20.0;
                let eval = patch
                    .evaluate(&k, Point2::new(u_const, v), 1, 1, EvaluateFlags::default())
                    .unwrap();
                let p = eval[0][0];
                let q = seam.evaluate_point(&k, v).unwrap();
                assert!(p.distance(q) < 1e-13, "side {side} v={v}: p={p:?} q={q:?}");

                // Distance to flanking R-cylinder axis is identically R = 5.
                let off = p - c_orig;
                let perp = off - c_dir * off.dot(c_dir);
                assert!((perp.length() - 5.0).abs() < 1e-13);

                // Exact G1: for v < 1, du is parallel to cylinder ruling c_dir.
                if iv < 20 {
                    let du = eval[1][0].unitize().unwrap();
                    assert!(du.cross(c_dir).length() < 1e-13);
                }
            }
        }

        // 3. Pole v = 1 collapses to floor apex P and dv is purely horizontal (G1 to floor F).
        let p_apex = spec.base_apex().unwrap();
        for iu in 0..=10 {
            let u = f64::from(iu) / 10.0;
            let eval = patch
                .evaluate(&k, Point2::new(u, 1.0), 1, 1, EvaluateFlags::default())
                .unwrap();
            assert!(eval[0][0].distance(p_apex) < 1e-13);
            let dv = eval[0][1].unitize().unwrap();
            assert!(dv.z.abs() < 1e-13);
        }
    }

    #[test]
    fn general_wedge_angles_regular_non_folding_and_g1() {
        let k = Kernel::default();
        for &(deg, r, big_r) in &[
            (30.0, 2.0, 6.0),
            (60.0, 1.5, 5.0),
            (90.0, 2.0, 5.0),
            (120.0, 3.0, 7.0),
            (165.0, 1.0, 4.0),
        ] {
            let spec = make_spec_angle(deg * PI / 180.0, r, big_r);
            let patch = Surface::from(spec.patch().unwrap());
            let [v0, v1] = spec.wall_contacts();
            let [t0, t1] = spec.flanking_wall_tangents().unwrap();
            let p_apex = spec.base_apex().unwrap();

            // Check floor apex distance to both walls is R.
            assert!(((p_apex - v0).dot(spec.wall_normals[0]) - big_r).abs() < 1e-12);
            assert!(((p_apex - v1).dot(spec.wall_normals[1]) - big_r).abs() < 1e-12);

            // Check interior normals are non-zero and consistent (never fold).
            let mut ref_sign = None;
            for iu in 1..10 {
                let u = f64::from(iu) / 10.0;
                for iv in 1..10 {
                    let v = f64::from(iv) / 10.0;
                    let eval = patch
                        .evaluate(&k, Point2::new(u, v), 1, 1, EvaluateFlags::default())
                        .unwrap();
                    let n = eval[1][0].cross(eval[0][1]);
                    assert!(
                        n.length() > 1e-8,
                        "degenerate normal at deg={deg}, u={u}, v={v}"
                    );
                    let s = n.dot(spec.base_normal).signum();
                    assert_ne!(s, 0.0);
                    if let Some(rs) = ref_sign {
                        assert_eq!(s, rs, "normal flipped at deg={deg}, u={u}, v={v}");
                    } else {
                        ref_sign = Some(s);
                    }
                }
            }

            // Check exact G1 along both side seams.
            for (u_const, t_wall) in [(0.0, t0), (1.0, t1)] {
                for iv in 0..10 {
                    let v = f64::from(iv) / 10.0;
                    let eval = patch
                        .evaluate(&k, Point2::new(u_const, v), 1, 1, EvaluateFlags::default())
                        .unwrap();
                    let du = eval[1][0].unitize().unwrap();
                    assert!(du.cross(t_wall).length() < 1e-12);
                }
            }
        }
    }

    #[test]
    fn equal_radius_limit_is_exact_sphere() {
        let k = Kernel::default();
        let spec = make_spec_angle(0.5 * PI, 3.0, 3.0);
        let centre = spec.axis_origin + spec.base_normal * 3.0;
        assert!(spec.base_apex().unwrap().distance(spec.axis_origin) < 1e-13);

        let patch = Surface::from(spec.patch().unwrap());
        for iu in 0..=10 {
            let u = f64::from(iu) / 10.0;
            for iv in 0..=10 {
                let v = f64::from(iv) / 10.0;
                let p = patch.evaluate_point(&k, Point2::new(u, v)).unwrap();
                assert!((p.distance(centre) - 3.0).abs() < 1e-13);
            }
        }
    }

    #[test]
    fn cylinder_seam_uv_lift_is_exact_on_surf_of_revolution() {
        let k = Kernel::default();
        let spec = TightCornerSpec::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(0.0, 0.0, 1.0),
            [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)],
            2.0,
            5.0,
        )
        .unwrap();

        // Build the exact flanking R=5 cylinder along wall y=10 (x in [12, 28]) just as
        // cylinder_fillet_geom_parts_of does: SurfOfRevolution with swap_uv.
        let gen = BSplineCurve::create_line_segment(
            3,
            Point3::new(12.0, 10.0, 15.0),
            Point3::new(28.0, 10.0, 15.0),
        )
        .unwrap();
        let mut rev = SurfOfRevolution::create_canonical(
            &k,
            Curve::from(gen),
            Point3::new(12.0, 5.0, 15.0),
            Vec3::new(-1.0, 0.0, 0.0),
            false,
        )
        .unwrap();
        let mut dom = rev.step_uv_domain();
        dom.max.x = 90.0;
        rev.adjust_step_uv_domain(&k, &dom).unwrap();
        let mut cyl = Surface::from(rev);
        cyl.swap_uv(&k).unwrap();

        for from_wall_to_floor in [true, false] {
            let seam_3d = Curve::from(spec.seam_curve(0, from_wall_to_floor).unwrap());
            let uv = TightCornerSpec::cylinder_seam_uv_curve(&k, &cyl, &seam_3d, 1e-6)
                .unwrap()
                .expect("exact rational cubic UV lift should succeed on cylinder");
            for i in 0..=40 {
                let s = f64::from(i) / 40.0;
                let p_uv = uv.evaluate_point(s).unwrap();
                let on_cyl = cyl.evaluate_point(&k, Point2::new(p_uv.x, p_uv.y)).unwrap();
                let on_3d = seam_3d.evaluate_point(&k, s).unwrap();
                assert!(
                    on_cyl.distance(on_3d) < 1e-12,
                    "s={s}: dist={}",
                    on_cyl.distance(on_3d)
                );
            }
        }
    }

    #[test]
    fn closed_form_volume_matches_numerical_integration_and_issue_17346() {
        let k = Kernel::default();
        // Verify #17346 exact total volume: 14204.941040741446 mm^3.
        let spec = make_spec_angle(0.5 * PI, 2.0, 5.0);
        let two_corners = 2.0 * spec.corner_volume_delta().unwrap();
        let straight = 20.0 * (1.0 - 0.25 * PI) * 25.0;
        let base_with_r2 = 14000.0 + 2.0 * 10.0 * (1.0 - 0.25 * PI) * 4.0;
        let total = base_with_r2 + straight + two_corners;
        assert!((total - 14_204.941_040_741_446).abs() < 1e-11);

        // Verify patch_volume_delta by midpoint surface quadrature of int z dA over patch
        // for 60 deg, 90 deg, and 120 deg!
        for &(deg, r, big_r) in &[(60.0, 2.0, 5.0), (90.0, 2.0, 5.0), (120.0, 3.0, 7.0)] {
            let s = make_spec_angle(deg * PI / 180.0, r, big_r);
            let patch = Surface::from(s.patch().unwrap());
            let z0 = s.axis_origin.z;
            let n = 80_usize;
            let h = 1.0 / (n as f64);
            let mut vol = 0.0;
            for iu in 0..n {
                let u = (iu as f64 + 0.5) * h;
                for iv in 0..n {
                    let v = (iv as f64 + 0.5) * h;
                    let eval = patch
                        .evaluate(&k, Point2::new(u, v), 1, 1, EvaluateFlags::default())
                        .unwrap();
                    let p = eval[0][0];
                    let da_z = eval[1][0].cross(eval[0][1]).z.abs();
                    vol += (p.z - z0) * da_z * h * h;
                }
            }
            let exact = s.patch_volume_delta().unwrap();
            assert!(
                (vol - exact).abs() < 1e-3 * exact,
                "deg={deg}: num={vol} exact={exact}"
            );
        }
    }

    #[test]
    fn hostile_inputs_refused_cleanly() {
        let o = Point3::new(0.0, 0.0, 0.0);
        let nf = Vec3::new(0.0, 0.0, 1.0);
        let n0 = Vec3::new(0.0, -1.0, 0.0);
        let n1 = Vec3::new(-1.0, 0.0, 0.0);

        assert!(TightCornerSpec::new(o, nf, [n0, n1], 0.0, 5.0).is_err());
        assert!(TightCornerSpec::new(o, nf, [n0, n1], -1.0, 5.0).is_err());
        assert!(TightCornerSpec::new(o, nf, [n0, n1], 5.0, 2.0).is_err());
        assert!(TightCornerSpec::new(o, nf, [n0, n1], f64::NAN, 5.0).is_err());
        assert!(TightCornerSpec::new(o, nf, [n0, n0], 2.0, 5.0).is_err()); // parallel walls
        assert!(TightCornerSpec::new(o, nf, [n0, -n0], 2.0, 5.0).is_err()); // anti-parallel
        assert!(TightCornerSpec::new(o, nf, [Vec3::new(0.0, -1.0, 0.2), n1], 2.0, 5.0).is_err());
    }

    #[test]
    fn definition_record_round_trip_transform_and_perturbation_refusal() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::extent2d::Extent2d;
        use crate::geom::vector2d::Vec2;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;
        use crate::surface::procedural_blend::convert::{corner_rebuild, corner_to_record};
        use crate::surface::procedural_blend::corner::CornerKind;
        use crate::surface::procedural_blend::record::{CornerRecord, SupportRecord};

        let k = Kernel::default();
        let spec = TightCornerSpec::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(0.0, 0.0, 1.0),
            [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)],
            2.0,
            5.0,
        )
        .unwrap();

        let dom = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
        let base = Surface::from(Plane::new(
            Point3::new(28.0, 8.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        let mut cyl_frame = Axis2Placement::default();
        cyl_frame
            .set_canonical(
                Point3::new(28.0, 8.0, 10.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            )
            .unwrap();
        let cylinder = Surface::from(
            Cone::create_canonical(&k, &cyl_frame, 2.0, 2.0, 10.0, false, false).unwrap(),
        );
        let wall0 = Surface::from(Plane::new(
            Point3::new(28.0, 10.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));
        let wall1 = Surface::from(Plane::new(
            Point3::new(30.0, 8.0, 10.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &dom,
        ));

        let parts = spec
            .build_fillet_geom_parts(&k, &base, &cylinder, [&wall0, &wall1], true, 1e-6)
            .unwrap();
        let surf = parts.surface;

        // Check definition kind, exactness, bound 0.0, all 4 real supports, and recertification 0.0.
        let pb = surf
            .procedural_blend()
            .expect("must carry corner definition");
        let corner_def = pb.corner().unwrap();
        assert_eq!(corner_def.kind(), CornerKind::TightCorner);
        assert!(corner_def.is_exact());
        assert_eq!(corner_def.bound(), 0.0);
        assert_eq!(pb.bound(), 0.0);
        for i in 0..4 {
            assert!(corner_def.support(i).is_some(), "missing support {i}");
        }
        assert!(corner_def.support(4).is_none());
        assert_eq!(pb.recertify(&k).unwrap(), 0.0);

        // JSON record round-trip and exact equality.
        let rec = corner_to_record(&k, &surf).unwrap();
        let json = serde_json::to_string(&rec).unwrap();
        let back = corner_rebuild(&k, &serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(corner_to_record(&k, &back).unwrap(), rec);

        // Rigid motion + uniform scale keeps recertification passing and reports exact distance 0.0.
        let mut moved = surf.copy(&k).unwrap();
        let mut frame = Axis2Placement::default();
        frame
            .set_canonical(
                Point3::new(15.0, -7.0, 3.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            )
            .unwrap();
        moved
            .transform(&k, &frame, Some(Vec3::new(2.5, 2.5, 2.5)))
            .unwrap();
        let moved_pb = moved.procedural_blend().unwrap();
        assert_eq!(moved_pb.bound(), 0.0);
        assert_eq!(moved_pb.recertify(&k).unwrap(), 0.0);

        // SwapUV keeps recertification passing.
        let mut swapped = surf.copy(&k).unwrap();
        swapped.swap_uv(&k).unwrap();
        assert_eq!(
            swapped.procedural_blend().unwrap().recertify(&k).unwrap(),
            0.0
        );

        // 1. Perturbed net control point is refused.
        let CornerRecord::TightCorner(ref orig) = rec else {
            panic!("expected TightCorner record");
        };
        let mut bad_net = orig.clone();
        bad_net.net.points[0][0] += 0.01;
        assert!(corner_rebuild(&k, &CornerRecord::TightCorner(bad_net)).is_err());

        // 2. Perturbed base plane support is refused even when spec + net are untouched.
        let mut bad_base = orig.clone();
        if let SupportRecord::Nurbs { ref mut form, .. } = bad_base.base {
            for pt in &mut form.points {
                pt[2] += 0.05;
            }
        }
        assert!(corner_rebuild(&k, &CornerRecord::TightCorner(bad_base)).is_err());

        // 3. Perturbed wall plane support is refused even when spec + net are untouched.
        let mut bad_wall = orig.clone();
        if let SupportRecord::Nurbs { ref mut form, .. } = bad_wall.walls[0] {
            for pt in &mut form.points {
                pt[1] += 0.05;
            }
        }
        assert!(corner_rebuild(&k, &CornerRecord::TightCorner(bad_wall)).is_err());

        // 4. Perturbed cylinder support is refused even when spec + net are untouched.
        let mut bad_cyl = orig.clone();
        if let SupportRecord::Nurbs {
            ref mut form,
            ref mut revolution,
            ..
        } = bad_cyl.cylinder
        {
            for pt in &mut form.points {
                pt[0] += 0.05;
            }
            if let Some(rev) = revolution.as_mut() {
                rev.origin[0] += 0.05;
            }
        }
        assert!(corner_rebuild(&k, &CornerRecord::TightCorner(bad_cyl)).is_err());
    }

    #[test]
    fn convex_outer_box_corner_dual_is_exact_g1() {
        let k = Kernel::default();
        // Outer convex corner of [0, 40] x [0, 20] x [0, 20] at (40, 20, 20), vertical r = 2,
        // top perimeter R = 5: ball-side normals point inward into material!
        let spec = TightCornerSpec::new(
            Point3::new(38.0, 18.0, 20.0),
            Vec3::new(0.0, 0.0, -1.0),
            [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)],
            2.0,
            5.0,
        )
        .unwrap();

        assert!(
            spec.sharp_corner()
                .unwrap()
                .distance(Point3::new(40.0, 20.0, 20.0))
                < 1e-13
        );
        assert!(
            spec.base_apex()
                .unwrap()
                .distance(Point3::new(35.0, 15.0, 20.0))
                < 1e-13
        );
        let [u0, u1] = spec.wall_rail_ends();
        assert!(u0.distance(Point3::new(38.0, 20.0, 15.0)) < 1e-13);
        assert!(u1.distance(Point3::new(40.0, 18.0, 15.0)) < 1e-13);

        let patch = Surface::from(spec.patch().unwrap());
        // v = 0 arc sits on cylinder at z = 15 with dv pointing along +z (-base_normal).
        for iu in 0..=10 {
            let u = f64::from(iu) / 10.0;
            let eval = patch
                .evaluate(&k, Point2::new(u, 0.0), 1, 1, EvaluateFlags::default())
                .unwrap();
            assert!((eval[0][0].z - 15.0).abs() < 1e-13);
            let dv = eval[0][1].unitize().unwrap();
            assert!((dv.dot(Vec3::new(0.0, 0.0, 1.0)) - 1.0).abs() < 1e-13);
        }
        // v = 1 pole collapses to (35, 15, 20) tangent to top plane z = 20.
        for iu in 0..=10 {
            let u = f64::from(iu) / 10.0;
            let eval = patch
                .evaluate(&k, Point2::new(u, 1.0), 1, 1, EvaluateFlags::default())
                .unwrap();
            assert!(eval[0][0].distance(Point3::new(35.0, 15.0, 20.0)) < 1e-13);
            assert!(eval[0][1].unitize().unwrap().z.abs() < 1e-13);
        }
    }
}
