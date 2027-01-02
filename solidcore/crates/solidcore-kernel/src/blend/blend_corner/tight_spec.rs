//! A tight corner's specification: the base, the corner cylinder, the walls and the round's
//! radius, and the exact patch they make. The corner surface's definition keeps it.

use crate::blend::blend_corner::patch::{bernstein_product_21, foot_on_surface, rational_span};
use crate::blend::fillet_exact::class::{BlendQuadric, QuadricKind};
use crate::blend::fillet_exact::rational::FilletGeomParts;
use crate::blend::fillet_section::station::as_b_spline;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::math::NOW;
use crate::nurbs::srf_basic::{WEIGHT_MAX, WEIGHT_MIN};
use crate::query::curve_folds::bernstein_product;
use crate::surface::extend::Continuity;
use crate::surface::implicit::{lies_on, AnalyticSupport, Implicit};
use crate::surface::side::BoxSide;
use crate::surface::surface::assert_valid::fails_net_fold_test;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use core::f64::consts::FRAC_1_SQRT_2;

const OP_CREATE: &str = "blend::blend_corner::tight_corner::TightCornerSpec::new";

/// Minimum half-turn cosine `cos(theta_0 / 2)` accepted (keeps the sharp-corner control point
/// finite and well-conditioned; corresponds to turn angles up to ~179.988 deg).
const MIN_HALF_TURN_COS: f64 = 1.0e-4;

/// Maximum `|n_i . n_F|` tolerated for walls square to the floor plane.
pub const ORTHO_TOL: f64 = 1.0e-6;

/// Minimum `1 - cos(theta_0 / 2)` accepted (excludes parallel walls `theta_0 ~ 0`).
const MIN_TURN_DROP: f64 = 1.0e-10;

/// Relative tolerance for certifying the lifted rational cubic UV curve on a flanking cylinder.
const UV_LIFT_REL_TOL: f64 = 1.0e-12;

/// How far, relative to the corner's own size, a net may lie from the one
/// [`TightCornerSpec::ball_patch_from_points`] makes and still be that surface: the rounding of
/// scaling a body, storing it and reading it back.
const SAME_NET_REL_TOL: f64 = 1.0e-10;

/// `cos(76 degrees)`: half the turn between walls 28 degrees apart
/// ([`TightCornerSpec::keeps_biquadratic_patch`]).
const SHARP_CORNER_HALF_TURN_COS: f64 = 0.241_921_895_599_667_7;

/// `cos(0.625 degrees)`: half the turn between walls 178.75 degrees apart
/// ([`TightCornerSpec::keeps_biquadratic_patch`]).
const FLAT_CORNER_HALF_TURN_COS: f64 = 0.999_940_505_000_149_7;

/// The rounding of a net's coordinates, relative to their distance from the origin, that
/// [`corner_of_ball_patch`] allows on top of [`SAME_NET_REL_TOL`]: some roundings of moving and
/// turning the body and of reading the corner off its points. It is no allowance for another
/// surface: 6e-8 a million away.
const SAME_NET_ROUNDOFF: f64 = 256.0 * f64::EPSILON;

/// Rounding allowance for recognizing the exact parallel-axis class of the curved
/// construction. A geometric tilt within `ORTHO_TOL` is not this class: projecting
/// such a cylinder into the base would replace its elliptic section by a circle.
const OFFSET_FRAME_ROUNDOFF: f64 = 64.0 * f64::EPSILON;

/// The exact frame of a tight-corner patch where a base round of radius `round_radius`
/// (`R >= r`) crosses a cylinder of radius `corner_radius` (`r`). The cylinder must cross
/// the base plane; two planar walls tangent to it determine the fan directly from this
/// frame, square to the base or not. A cylindrical wall, always square to the base,
/// retains its exact offsets in [`CylindricalCornerOffsets`]. A chamfer of distance `R`
/// between planes takes the same spec, its corner the patch's chord surface
/// ([`Self::chord_patch_for_rails`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TightCornerSpec {
    /// Point `O_r` where the cylinder axis intersects the base plane `F`.
    pub axis_origin: Point3,
    /// Unit outward normal `n_F` of the floor plane `F` (pointing into air / toward the ball).
    pub base_normal: Vec3,
    /// Unit ball-side normals `[n_1, n_2]` at the original wall tangencies, pointing toward
    /// `O_r`, ordered from the start (`u = 0`) to the end (`u = 1`) of the arc edge.
    /// For a curved wall its own offsets retain the changing normal beyond that tangency.
    pub wall_normals: [Vec3; 2],
    /// Radius `r > 0` of the corner cylinder `Cr`.
    pub corner_radius: f64,
    /// Radius `R >= r` of the floor round.
    pub round_radius: f64,
}

/// Actual wall offsets, before constructing a corner surface. A cylindrical offset
/// is not the existing planar fan with a different apex.
#[derive(Debug, Clone, Copy)]
pub enum TightCornerSupports {
    /// The existing two-plane construction, with unchanged intersection arithmetic.
    Planar {
        /// The planar fan's specification.
        spec: TightCornerSpec,
        /// Intersection of the unoffset walls and the base.
        sharp_corner: Point3,
        /// Intersection of the walls offset by R and the base.
        apex: Point3,
    },
    /// Contacts for one plane and one cylinder, or two cylinders, square to the base. This
    /// is not a certified corner patch or a proof of room within trimmed faces.
    Cylindrical(CylindricalCornerOffsets),
}

/// A cylindrical wall square to the base: the projection of its axis into the base, its
/// radius, and the ball's side (+1 away from the axis, -1 towards it).
#[derive(Debug, Clone, Copy)]
pub struct RoundWall {
    /// The axis's point in the base.
    pub origin: Point3,
    /// The cylinder's radius.
    pub radius: f64,
    /// +1 where the ball rolls outside the cylinder, -1 inside.
    pub side: f64,
}

impl RoundWall {
    /// The wall's radius once moved by `q` towards the ball.
    #[must_use]
    pub const fn offset_radius(&self, q: f64) -> f64 {
        self.radius + self.side * q
    }
}

/// The two walls beside a tight corner's tip, at least one of them a cylinder.
#[derive(Debug, Clone, Copy)]
pub enum OffsetWalls {
    /// One plane and one cylinder.
    PlaneAndRound {
        /// The plane's side in the original pair.
        plane_side: usize,
        /// The plane's unit normal towards the ball.
        plane_normal: Vec3,
        /// The other wall.
        round: RoundWall,
    },
    /// Two cylinders, in the order of the original pair (#20175).
    Rounds([RoundWall; 2]),
}

/// Exact offsets of one planar wall and one cylindrical wall, or of two cylindrical ones.
/// For plane normal n,
/// axis projection C, cylinder radius B and ball side s = +/-1, the section join
/// P(q) solves n.(P-W) = q and |P-C| = B+s*q. Its branch follows the original
/// corner centre O, never a tangent plane to the cylindrical wall. Two cylinders give the
/// join |P-C1| = B1+s1*q, |P-C2| = B2+s2*q, on O's side of the line C1 C2.
#[derive(Debug, Clone, Copy)]
pub struct CylindricalCornerOffsets {
    frame: TightCornerSpec,
    walls: OffsetWalls,
    branch: Vec3,
    tol: f64,
}

impl CylindricalCornerOffsets {
    /// The same offsets with the two walls exchanged, for the opposite direction
    /// of the pseudo-B-rep's tip rail. The geometric branch itself does not move.
    #[must_use]
    pub fn reversed_walls(self) -> Self {
        let [n0, n1] = self.frame.wall_normals;
        Self {
            frame: TightCornerSpec {
                wall_normals: [n1, n0],
                ..self.frame
            },
            walls: match self.walls {
                OffsetWalls::PlaneAndRound {
                    plane_side,
                    plane_normal,
                    round,
                } => OffsetWalls::PlaneAndRound {
                    plane_side: 1 - plane_side,
                    plane_normal,
                    round,
                },
                OffsetWalls::Rounds([a, b]) => OffsetWalls::Rounds([b, a]),
            },
            ..self
        }
    }

    /// The original tip cylinder's frame, in the input walls' order.
    #[must_use]
    pub const fn frame(&self) -> TightCornerSpec {
        self.frame
    }

    /// The two walls.
    #[must_use]
    pub const fn walls(&self) -> OffsetWalls {
        self.walls
    }

    /// The unit direction in the base from the walls' own line to the corner's axis: along
    /// the plane, or across the line of two cylinders' axes.
    #[must_use]
    pub const fn branch(&self) -> Vec3 {
        self.branch
    }

    /// The cylindrical wall on `side` of the original pair, or `None` where it is the plane.
    #[must_use]
    pub const fn round_wall(&self, side: usize) -> Option<RoundWall> {
        match (self.walls, side) {
            (
                OffsetWalls::PlaneAndRound {
                    plane_side, round, ..
                },
                _,
            ) if plane_side != side => Some(round),
            (OffsetWalls::Rounds([a, _]), 0) => Some(a),
            (OffsetWalls::Rounds([_, b]), 1) => Some(b),
            _ => None,
        }
    }

    /// The tolerance used to certify the actual supports.
    #[must_use]
    pub const fn tolerance(&self) -> f64 {
        self.tol
    }

    /// The caller has already checked the base and corner cylinder. Certify a curved
    /// wall on its own cylinder, including tangency and the ball's side.
    fn certified_round_wall(
        k: &Kernel,
        frame: &TightCornerSpec,
        curved_normal: Vec3,
        wall: &Surface,
        tol: f64,
    ) -> Result<RoundWall> {
        let (point, axis, radius) = certified_cylinder(k, wall, tol)?;
        if !(is_finite_point(point)
            && is_finite_point(axis)
            && radius.is_finite()
            && radius > EFF_ZERO
            && axis.cross(frame.base_normal).length() <= OFFSET_FRAME_ROUNDOFF)
        {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner wall cylinder is not perpendicular to the base",
            ));
        }
        let origin = point - frame.base_normal * (point - frame.axis_origin).dot(frame.base_normal);
        let contact = frame.axis_origin - curved_normal * frame.corner_radius;
        let radial = contact - origin;
        let outward = radial.unitize()?;
        let side = if outward.dot(curved_normal) > 0.0 {
            1.0
        } else {
            -1.0
        };
        let sin_tol = (tol / frame.corner_radius).clamp(1.0e-9, 1.0e-3);
        if (radial.length() - radius).abs() > tol || outward.cross(curved_normal).length() > sin_tol
        {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner wall cylinder is not tangent on the ball side",
            ));
        }
        Ok(RoundWall {
            origin,
            radius,
            side,
        })
    }

    /// One planar and one cylindrical wall.
    fn derive(
        k: &Kernel,
        frame: TightCornerSpec,
        plane_side: usize,
        wall: &Surface,
        tol: f64,
    ) -> Result<Self> {
        let (plane_normal, curved_normal) = match (plane_side, frame.wall_normals) {
            (0, [n0, n1]) => (n0, n1),
            (1, [n0, n1]) => (n1, n0),
            _ => {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "invalid planar wall side",
                ))
            }
        };
        let round = Self::certified_round_wall(k, &frame, curved_normal, wall, tol)?;
        let tangent = frame.base_normal.cross(plane_normal).unitize()?;
        Self::certified(
            frame,
            OffsetWalls::PlaneAndRound {
                plane_side,
                plane_normal,
                round,
            },
            round.origin,
            tangent,
            tol,
        )
    }

    /// Two cylindrical walls (#20175).
    fn derive_rounds(
        k: &Kernel,
        frame: TightCornerSpec,
        walls: [&Surface; 2],
        tol: f64,
    ) -> Result<Self> {
        let [n0, n1] = frame.wall_normals;
        let a = Self::certified_round_wall(k, &frame, n0, walls[0], tol)?;
        let b = Self::certified_round_wall(k, &frame, n1, walls[1], tol)?;
        let tangent = frame.base_normal.cross(b.origin - a.origin).unitize()?;
        Self::certified(frame, OffsetWalls::Rounds([a, b]), a.origin, tangent, tol)
    }

    /// The offsets on the branch of the corner's own axis, with the ball's contacts proved.
    fn certified(
        frame: TightCornerSpec,
        walls: OffsetWalls,
        origin: Point3,
        tangent: Vec3,
        tol: f64,
    ) -> Result<Self> {
        let branch = if (frame.axis_origin - origin).dot(tangent) > 0.0 {
            tangent
        } else {
            -tangent
        };
        let offsets = Self {
            frame,
            walls,
            branch,
            tol,
        };
        // With a plane, rho(q)^2-a(q)^2 is affine in q (the quadratic terms cancel), as is
        // rho. Two cylinders intersect while the triangle C1 C2 P is a real one: each of its
        // three inequalities is affine in q too. Positive endpoints so prove a regular
        // intersection over all of [0,R]. A negative radicand is never clamped to make a
        // ball fit.
        offsets.join_at_offset(0.0)?;
        offsets.join_at_offset(frame.round_radius)?;
        offsets.ball_center()?;
        offsets.wall_contacts()?;
        if offsets
            .join_at_offset(frame.corner_radius)?
            .distance(frame.axis_origin)
            > tol
        {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner wall offsets do not meet at the corner cylinder's axis",
            ));
        }
        Ok(offsets)
    }

    /// Intersection in the base plane of the real walls offset by q towards the ball.
    /// At q=r this is O; at q=R it is the floor contact of the ball touching both walls.
    ///
    /// # Errors
    /// Non-finite/out-of-range q, a collapsed cylinder offset, or no regular intersection.
    pub fn join_at_offset(&self, q: f64) -> Result<Point3> {
        if !(q.is_finite() && q >= 0.0 && q <= self.frame.round_radius) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "wall offset must lie in [0,R]",
            ));
        }
        let (origin, direction, along, transverse2, rho) = match self.walls {
            OffsetWalls::PlaneAndRound {
                plane_normal,
                round,
                ..
            } => {
                let along = (self.frame.axis_origin - round.origin).dot(plane_normal)
                    + (q - self.frame.corner_radius);
                let rho = round.offset_radius(q);
                let transverse2 = (rho - along) * (rho + along);
                (round.origin, plane_normal, along, transverse2, rho)
            }
            OffsetWalls::Rounds([a, b]) => {
                let (ra, rb) = (a.offset_radius(q), b.offset_radius(q));
                let apart = b.origin - a.origin;
                let length = apart.length();
                let along = 0.5 * (length + (ra - rb) * (ra + rb) / length);
                // Four times the triangle's area, squared (Heron), over (2 length)^2.
                let heron = (ra + rb + length)
                    * (ra + rb - length)
                    * (length + (ra - rb))
                    * (length - (ra - rb));
                (
                    a.origin,
                    apart.unitize()?,
                    along,
                    heron / (4.0 * length * length),
                    ra.min(rb),
                )
            }
        };
        if !(rho.is_finite()
            && rho > EFF_ZERO
            && along.is_finite()
            && transverse2.is_finite()
            && transverse2 > 0.0)
        {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "the ball does not fit the plane and cylindrical wall offsets",
            ));
        }
        let join = origin + direction * along + self.branch * transverse2.sqrt();
        if !is_finite_point(join) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "non-finite wall offset intersection",
            ));
        }
        Ok(join)
    }

    /// Centre of the radius-R ball touching the base and both real walls.
    ///
    /// # Errors
    /// Those of [`Self::join_at_offset`], or a non-finite centre.
    pub fn ball_center(&self) -> Result<Point3> {
        let center = self.join_at_offset(self.frame.round_radius)?
            + self.frame.base_normal * self.frame.round_radius;
        if !is_finite_point(center) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "non-finite ball centre",
            ));
        }
        Ok(center)
    }

    /// Ball contacts on the real walls, in the original support order. The curved
    /// foot uses its radial normal at the new centre, not at the old corner tangency.
    ///
    /// # Errors
    /// Those of [`Self::ball_center`] and radial normalization.
    pub fn wall_contacts(&self) -> Result<[Point3; 2]> {
        let center = self.ball_center()?;
        let up = self.frame.base_normal * self.frame.round_radius;
        let foot = |wall: RoundWall| -> Result<Point3> {
            let radial = (center - up - wall.origin).unitize()?;
            Ok(wall.origin + radial * wall.radius + up)
        };
        let feet = match self.walls {
            OffsetWalls::PlaneAndRound {
                plane_side,
                plane_normal,
                round,
            } => {
                let planar = center - plane_normal * self.frame.round_radius;
                if plane_side == 0 {
                    [planar, foot(round)?]
                } else {
                    [foot(round)?, planar]
                }
            }
            OffsetWalls::Rounds([a, b]) => [foot(a)?, foot(b)?],
        };
        if !feet.into_iter().all(is_finite_point) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "non-finite wall contact",
            ));
        }
        Ok(feet)
    }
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
    /// `P` (intersection of the base plane with both flanking rounds' base rails) directly
    /// from the four actual support surfaces (`base`, `cylinder`,
    /// `walls`), using `(ball_base_hint, ball_wall_hints)` to orient the plane normals onto the
    /// ball side and verify alignment.
    ///
    /// Proves that `base` and `walls` are planes, `cylinder` is a certified circular cylinder
    /// transverse to `base`, both walls are parallel to its axis and tangent to `cylinder`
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
        match Self::derive_support_geometry(
            k,
            base,
            cylinder,
            walls,
            round_radius,
            ball_base_hint,
            ball_wall_hints,
            tol,
        )? {
            TightCornerSupports::Planar {
                spec,
                sharp_corner,
                apex,
            } => Ok((spec, sharp_corner, apex)),
            TightCornerSupports::Cylindrical(_) => Err(SolidError::invalid_input(
                OP_CREATE,
                "a cylindrical-wall corner needs its smooth fan, not the planar bridge patch",
            )),
        }
    }

    /// Derives real support offsets. Two planes retain the existing fan specification;
    /// one plane and one cylinder, or two cylinders, give exact offset contacts for the smooth fan.
    /// This does not authorize a planar fan or bypass the ball/trimmed-face room checks.
    ///
    /// # Errors
    /// Invalid support geometry, walls other than planes/cylinders, or no regular
    /// intersection of the offset walls. Room within trimming loops is a separate check.
    #[allow(clippy::too_many_arguments)]
    pub fn derive_support_geometry(
        k: &Kernel,
        base: &Surface,
        cylinder: &Surface,
        walls: [&Surface; 2],
        round_radius: f64,
        ball_base_hint: Vec3,
        ball_wall_hints: [Vec3; 2],
        tol: f64,
    ) -> Result<TightCornerSupports> {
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
        if cyl_axis.dot(n_f).abs() <= EFF_ZERO {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner cylinder axis is parallel to the base plane",
            ));
        }
        let axis_origin =
            cyl_point - cyl_axis * ((cyl_point - bp.point).dot(n_f) / cyl_axis.dot(n_f));

        let [w0, w1] = walls;
        let mut wp0 = w0.is_planar(k, tol)?;
        let mut wp1 = w1.is_planar(k, tol)?;
        // An actual cylinder remains curved, even when its finite patch happens
        // to lie within the planarity tolerance. Keep the two-plane arithmetic.
        if matches!(
            AnalyticSupport::of(w0),
            Some(AnalyticSupport::Cylinder { .. })
        ) {
            wp0.is_planar = false;
        }
        if matches!(
            AnalyticSupport::of(w1),
            Some(AnalyticSupport::Cylinder { .. })
        ) {
            wp1.is_planar = false;
        }
        if !wp0.is_planar && !wp1.is_planar {
            if cyl_axis.cross(n_f).length() > OFFSET_FRAME_ROUNDOFF
                || hint_w0.dot(n_f).abs() > OFFSET_FRAME_ROUNDOFF
                || hint_w1.dot(n_f).abs() > OFFSET_FRAME_ROUNDOFF
            {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "cylindrical-wall offsets require parallel cylinder axes square to the base",
                ));
            }
            // The fan's tangent-plane proof needs the base to be an actual plane.
            let exact = match as_b_spline(k, base)? {
                Some(form) => lies_on(
                    &form,
                    &Implicit::Plane {
                        origin: bp.point,
                        normal: n_f,
                    },
                )?,
                None => false,
            };
            if !exact {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "smooth corner support is not an exact plane",
                ));
            }
            let frame = Self::new(axis_origin, n_f, [hint_w0, hint_w1], r, round_radius)?;
            return Ok(TightCornerSupports::Cylindrical(
                CylindricalCornerOffsets::derive_rounds(k, frame, walls, tol)?,
            ));
        }
        if !wp0.is_planar || !wp1.is_planar {
            let (plane_side, plane, plane_hint, curved, curved_hint) =
                match (wp0.is_planar, wp1.is_planar) {
                    (true, false) => (0, wp0, hint_w0, w1, hint_w1),
                    (false, true) => (1, wp1, hint_w1, w0, hint_w0),
                    _ => {
                        return Err(SolidError::invalid_input(
                            OP_CREATE,
                            "tight-corner walls are neither planes nor cylinders",
                        ))
                    }
                };
            let plane_normal = if plane.normal.dot(plane_hint) >= 0.0 {
                plane.normal
            } else {
                -plane.normal
            }
            .unitize()?;
            if cyl_axis.cross(n_f).length() > OFFSET_FRAME_ROUNDOFF
                || plane_normal.dot(n_f).abs() > OFFSET_FRAME_ROUNDOFF
                || curved_hint.dot(n_f).abs() > OFFSET_FRAME_ROUNDOFF
            {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "cylindrical-wall offsets require parallel cylinder axes square to the base",
                ));
            }
            if plane_normal.cross(plane_hint).length() > sin_tol
                || ((axis_origin - plane.point).dot(plane_normal) - r).abs() > tol
            {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "tight-corner wall plane is not tangent on the ball side",
                ));
            }
            // The curved fan's tangent-plane proof needs actual planes, not
            // surfaces whose sampled deviation merely fits the planarity budget.
            // Keep this identity check out of the unchanged two-plane branch.
            let planar_wall = if plane_side == 0 { w0 } else { w1 };
            for (support, origin, normal) in [
                (base, bp.point, n_f),
                (planar_wall, plane.point, plane_normal),
            ] {
                let Some(form) = as_b_spline(k, support)? else {
                    return Err(SolidError::invalid_input(
                        OP_CREATE,
                        "smooth corner plane support has no NURBS form",
                    ));
                };
                if !lies_on(&form, &Implicit::Plane { origin, normal })? {
                    return Err(SolidError::invalid_input(
                        OP_CREATE,
                        "smooth corner support is not an exact plane",
                    ));
                }
            }
            let normals = if plane_side == 0 {
                [plane_normal, curved_hint]
            } else {
                [curved_hint, plane_normal]
            };
            let frame = Self::new(axis_origin, n_f, normals, r, round_radius)?;
            return Ok(TightCornerSupports::Cylindrical(
                CylindricalCornerOffsets::derive(k, frame, plane_side, curved, tol)?,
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
            if oriented.dot(cyl_axis).abs() > sin_tol.max(ORTHO_TOL) {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "tight-corner wall plane is not parallel to the cylinder axis",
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

        let spec = Self::new(axis_origin, n_f, [n0, n1], r, round_radius)?;
        Ok(TightCornerSupports::Planar {
            spec,
            sharp_corner: spec.sharp_corner()?,
            apex: spec.base_apex()?,
        })
    }
    /// Validates and constructs a [`TightCornerSpec`].
    ///
    /// Checks finiteness, `corner_radius > 0`, `round_radius >= corner_radius`, unit normals,
    /// a cylinder axis transverse to the base, and a strict turn angle `theta_0 in (0, pi)`.
    /// The base apex must lie strictly inside the arc's tangent half-planes.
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
        // The support planes stand r from O along these unit normals. Silently
        // normalizing a non-unit input changes those distances, hence the supports.
        for normal in [base_normal, w0, w1] {
            if (normal.length() - 1.0).abs() > ORTHO_TOL {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "a tight-corner corner's normals must be unit vectors",
                ));
            }
        }
        let nf = base_normal.unitize()?;
        let mut n0 = w0.unitize()?;
        let mut n1 = w1.unitize()?;
        // Walls square to the floor but for the rounding they were made or read with are taken as
        // square, so the corner between them is the ball's (#42251) wherever the part lies.
        if [n0, n1].iter().all(|n| n.dot(nf).abs() <= ORTHO_TOL) {
            n0 = (n0 - nf * n0.dot(nf)).unitize()?;
            n1 = (n1 - nf * n1.dot(nf)).unitize()?;
        }
        if n0.cross(n1).dot(nf).abs() <= EFF_ZERO {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner cylinder must cross the base plane",
            ));
        }
        let sum = n0 + n1;
        let half_cos = 0.5 * sum.length();
        if !(half_cos > MIN_HALF_TURN_COS && 1.0 - half_cos > MIN_TURN_DROP) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner requires a strict turn angle between 0 and pi",
            ));
        }
        let round_radius = round_radius.max(corner_radius);
        let spec = Self {
            axis_origin,
            base_normal: nf,
            wall_normals: [n0, n1],
            corner_radius,
            round_radius,
        };
        spec.certify_polar_map()?;
        Ok(spec)
    }

    /// Validates an already-normalized [`TightCornerSpec`] read from a record or definition
    /// without altering its stored floating-point bits (so record round-trip is bit-exact).
    ///
    /// # Errors
    ///
    /// `InvalidInput` if a normal is non-unit, the cylinder is parallel to the base,
    /// the polar map is not regular, or any scalar precondition fails.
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
        if w0.cross(w1).dot(self.base_normal).abs() <= EFF_ZERO {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner cylinder must cross the base plane",
            ));
        }
        let half_cos = 0.5 * (w0 + w1).length();
        if !(half_cos > MIN_HALF_TURN_COS && 1.0 - half_cos > MIN_TURN_DROP) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a tight-corner corner requires a strict turn angle between 0 and pi",
            ));
        }
        self.certify_polar_map()?;
        Ok(self)
    }

    /// Cylinder ruling per unit signed distance from the base plane. Its direction follows
    /// the ball side even when the walls are swapped or the part is mirrored.
    #[must_use]
    pub fn height_direction(&self) -> Vec3 {
        let [n0, n1] = self.wall_normals;
        let axis = n0.cross(n1);
        axis / axis.dot(self.base_normal)
    }

    /// Whether the walls stand on the base to the rounding of unit vectors: a square corner
    /// turned in space, whose dot products are a few ulps, not zero.
    fn square_walls(&self) -> bool {
        self.wall_normals
            .iter()
            .all(|n| n.dot(self.base_normal).abs() <= 8.0 * f64::EPSILON)
    }

    fn base_intersection(&self, distances: [f64; 2]) -> Point3 {
        let [n0, n1] = self.wall_normals;
        let [d0, d1] = distances;
        self.axis_origin
            + (n1.cross(self.base_normal) * d0 + self.base_normal.cross(n0) * d1)
                / n0.cross(n1).dot(self.base_normal)
    }

    // A positive Bernstein numerator for r + n(u).(P - O) certifies that the arc,
    // viewed from P, has a strict turn throughout. In coordinates along g the patch is
    // (P + alpha(u,v)*(V(u)-P), beta(u,v)). beta decreases strictly with v;
    // at fixed beta the angular derivative cannot vanish: its determinant with V-P is
    // alpha*det(V',V-P), nonzero by this certificate. Thus the interior cannot fold.
    fn certify_polar_map(&self) -> Result<()> {
        if self.square_walls() {
            // R >= r puts P on the axis or beyond it, opposite the minor corner arc.
            return Ok(());
        }
        let p = self.base_apex()? - self.axis_origin;
        let [n0, n1] = self.wall_normals;
        let ch = self.half_turn_cos();
        let middle = (n0 + n1) / (2.0 * ch * ch);
        if [n0, middle, n1]
            .into_iter()
            .any(|n| self.corner_radius + n.dot(p) <= EFF_ZERO)
        {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "tight-corner apex does not certify a regular polar patch over the cylinder arc",
            ));
        }
        Ok(())
    }

    fn seam_weight(&self, normal: Vec3) -> f64 {
        ((1.0 + normal.dot(self.base_normal)) * 0.5).sqrt()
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
        if !self.square_walls() {
            return Ok(self.base_intersection([-self.corner_radius; 2]));
        }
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

    /// Exact base apex `P`: `n_i.(P - O_r) = R(1 - n_i.n_F) - r` and `P` lies on `F`.
    /// With square walls this is `O_r + ((R - r) / c_h) b`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `half_turn_cos` is degenerate.
    pub fn base_apex(&self) -> Result<Point3> {
        if !self.square_walls() {
            return Ok(self.base_intersection(self.wall_normals.map(|n| {
                self.round_radius * (1.0 - n.dot(self.base_normal)) - self.corner_radius
            })));
        }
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

    /// Cylinder/wall contacts on the base, obtained by intersecting the tangent
    /// generators `O_r - r n_i + t g` with `F`.
    #[must_use]
    pub fn wall_contacts(&self) -> [Point3; 2] {
        if self.square_walls() {
            let [n0, n1] = self.wall_normals;
            return [
                self.axis_origin - n0 * self.corner_radius,
                self.axis_origin - n1 * self.corner_radius,
            ];
        }
        let g = self.height_direction();
        self.wall_normals.map(|n| {
            self.axis_origin - n * self.corner_radius
                + g * (self.corner_radius * n.dot(self.base_normal))
        })
    }

    /// Wall rail endpoints `U_i = V_i + R(1 - n_i.n_F) g` on `Cr`, where `g` is the
    /// cylinder ruling per unit height. Their ball centres `U_i + R n_i` are at depth R.
    #[must_use]
    pub fn wall_rail_ends(&self) -> [Point3; 2] {
        let [v0, v1] = self.wall_contacts();
        if self.square_walls() {
            let up = self.base_normal * self.round_radius;
            return [v0 + up, v1 + up];
        }
        let g = self.height_direction();
        let [n0, n1] = self.wall_normals;
        [
            v0 + g * (self.round_radius * (1.0 - n0.dot(self.base_normal))),
            v1 + g * (self.round_radius * (1.0 - n1.dot(self.base_normal))),
        ]
    }

    /// Base contact points `Q_i = U_i + R n_i - R n_F` of the flanking cylinders,
    /// in the circular sections through their wall contacts.
    #[must_use]
    pub fn flanking_base_contacts(&self) -> [Point3; 2] {
        if self.square_walls() {
            let [v0, v1] = self.wall_contacts();
            let [n0, n1] = self.wall_normals;
            return [v0 + n0 * self.round_radius, v1 + n1 * self.round_radius];
        }
        let [u0, u1] = self.wall_rail_ends();
        let [n0, n1] = self.wall_normals;
        let down = self.base_normal * self.round_radius;
        [
            u0 + n0 * self.round_radius - down,
            u1 + n1 * self.round_radius - down,
        ]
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

    /// Maximum nonnegative base-apex overhang along either flanking straight edge.
    /// With square walls this is `(R - r) tan(theta_0 / 2)`. A drafted corner can have
    /// its apex behind a tangent vertex, requiring no room beyond that vertex.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `half_turn_cos` is degenerate.
    pub fn base_setback_from_tangent(&self) -> Result<f64> {
        if !self.square_walls() {
            let p = self.base_apex()?;
            let [v0, v1] = self.wall_contacts();
            let [t0, t1] = self.flanking_wall_tangents()?;
            return Ok((p - v0).dot(t0).max((p - v1).dot(t1)).max(0.0));
        }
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

    /// Builds the rational corner patch tight corners between square walls were built with before
    /// #42251 (`u` from `V_1` to `V_2`, `v = 0` at the cylinder rail, `v = 1` at the base pole `P`).
    /// Square walls retain the biquadratic net; oblique walls use the same conic construction with
    /// cubic height/weight interpolation.
    ///
    /// # Errors
    ///
    /// Those of [`Self::sharp_corner`], [`Self::base_apex`], and [`BSplineSurface::create_canonical`].
    pub fn patch(&self) -> Result<BSplineSurface> {
        self.patch_for_rails(false)
    }

    /// Builds the exact rational Bézier surface oriented for a fillet solver's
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

    /// Builds the exact rational Bézier surface from explicit virtual sharp
    /// corner `v_sharp` (`F ∩ W1 ∩ W2`) and base-rail intersection `p_apex`,
    /// derived directly from the actual support faces.
    ///
    /// Bodies saved before #42251 hold this patch. It has the sides and the tangent planes along
    /// them of [`Self::ball_patch_from_points`], but between them it leaves the ball's surface
    /// and bends tighter than `r`, so new corners are built with it only where the ball's net
    /// would not do ([`Self::build_fillet_geom_parts`]).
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
        if !self.square_walls() {
            return self.oblique_patch(base_is_rail0, v_sharp, p_apex);
        }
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

    /// Let `V(u)` be the exact cylinder/base ellipse, `g` its ruling with `n_F.g = 1`,
    /// and `P` the intersection of the flanks' base rails. The patch is the rational conic
    /// `[V(u) + h(u) g, V(u), P]`, weighted `[1, w(u), 1]`. At side `i`,
    /// `h_i = R (1 - n_i.n_F)` and `w_i = sqrt((1 + n_i.n_F)/2)`: projection along the
    /// flank ruling gives exactly its radius-R circle. Cubic Hermite interpolation of `h,w`
    /// with zero endpoint derivatives makes the cross-seam derivative parallel to that
    /// ruling, hence G1 to each flank even with unequal draft. The middle row is on the
    /// base (G1 at P), and the wall derivative is along g (G1 to the original cylinder).
    /// Positive Bernstein weights keep the quotient finite. Multiplying the quadratic
    /// ellipse by those cubics gives degree (5,2), with no fitting or sampled decisions.
    fn oblique_patch(
        &self,
        base_is_rail0: bool,
        v_sharp: Point3,
        p_apex: Point3,
    ) -> Result<BSplineSurface> {
        let [v0, v1] = self.wall_contacts();
        let g = self.height_direction();
        let [n0, n1] = self.wall_normals;
        let h0 = self.round_radius * (1.0 - n0.dot(self.base_normal));
        let h1 = self.round_radius * (1.0 - n1.dot(self.base_normal));
        let w0 = self.seam_weight(n0);
        let w1 = self.seam_weight(n1);
        let h = [h0, h0, h1, h1];
        let w = [w0, w0, w1, w1];
        // C(2,i) C(3,j) / C(5,i+j): Bernstein product, also degree elevation
        // when the cubic factor is 1. All indices are bounded by these fixed arrays.
        let product = [
            [1.0, 0.6, 0.3, 0.1],
            [0.4, 0.6, 0.6, 0.4],
            [0.1, 0.3, 0.6, 1.0],
        ];
        let mut top_num = [Vec3::ZERO; 6];
        let mut mid_num = [Vec3::ZERO; 6];
        let mut top_den = [0.0_f64; 6];
        let mut mid_den = [0.0_f64; 6];
        for (i, ((v, wu), factors)) in [v0, v_sharp, v1]
            .into_iter()
            .zip([1.0, self.half_turn_cos(), 1.0])
            .zip(product)
            .enumerate()
        {
            for (j, ((factor, hj), wj)) in factors.into_iter().zip(h).zip(w).enumerate() {
                if let (Some(tn), Some(mn), Some(td), Some(md)) = (
                    top_num.get_mut(i + j),
                    mid_num.get_mut(i + j),
                    top_den.get_mut(i + j),
                    mid_den.get_mut(i + j),
                ) {
                    let f = factor * wu;
                    *tn += (v + g * hj) * f;
                    *mn += v * (f * wj);
                    *td += f;
                    *md += f * wj;
                }
            }
        }
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for (((tn, mn), td), md) in top_num.into_iter().zip(mid_num).zip(top_den).zip(mid_den) {
            let top = tn / td;
            let mid = mn / md;
            let cols = if base_is_rail0 {
                [(p_apex, td), (mid, md), (top, td)]
            } else {
                [(top, td), (mid, md), (p_apex, td)]
            };
            for (point, weight) in cols {
                points.push(point);
                weights.push(weight);
            }
        }
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 5,
            v_degree: 2,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[6, 6],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: Some(&weights),
            uv_domain: None,
        })
    }

    /// Builds the surface the ball rolls out in the corner (#42251), exactly, as a rational Bézier
    /// patch of degree `(2, 8)`, from the same points as [`Self::patch_from_points`]: `u` runs
    /// from `V_1` to `V_2` and `v` between the arc on `Cr` and the apex `P`.
    ///
    /// The flanking rounds' axes lie `R` off the base and `R` off their walls. The ball of radius
    /// `r` that touches both rounds from inside has its centre `R - r` from both axes, on the
    /// quarter ellipse `C = O + (P - O) (1 - c) + n_F (R - (R - r) s)`, with `(c, s)` the cosine
    /// and sine of an angle from 0 (the ball in `Cr`) to 90 degrees (the ball on the base at
    /// `P`). It touches round `i` at `C - r m_i`, `m_i = c n_i + s n_F`, and the patch's section
    /// there is the ball's arc between the two contacts. Every principal radius of such a canal
    /// surface is at least `r`, so an offset by less than `r` never folds.
    ///
    /// With `w = [1, 1/sqrt 2, 1]` the seams' weights, `c = c_w / w` and `s = s_w / w` are
    /// quadratics over `w`. The half angle `a` of a section has `cos^2 a = (1 + m_1 . m_2) / 2 =
    /// 1 - (c s_h)^2`, `s_h = sin(theta_0 / 2)`, which is `f g / w^2` with `f = w - s_h c_w` and
    /// `g = w + s_h c_w`. So the arc is the conic of weights `f w^2, f g t, g t^2`, polynomial in
    /// `v` with no square root, for any quadratic `t`, which only moves the points of a section
    /// along it. `t / w` runs from `c_h / (1 + s_h)`, level there, to 1: both ends' weights are
    /// equal at `v = 0` (the arc on `Cr` keeps its weights `[1, c_h, 1]`) and at the apex and
    /// nearly so between, so a section's points are spread evenly, and the lines of constant `u`
    /// leave the arc along `Cr`'s rulings. The sides `u = 0` and `u = 1` are the seams'
    /// quadratics times a common factor, so [`Self::patch_seam_uv_curve`] holds pointwise.
    ///
    /// The apex weighs `1 / (1 - s_h)`, which grows as the walls close in on each other. Past
    /// about 163 degrees of turn all weights are halved until they are within what a net holds;
    /// past about 176 degrees none of that is enough, and there is no such patch: `None`. Nor is
    /// there one between drafted walls, whose rounds' axes are not in one plane with the ball's
    /// centres; [`Self::patch_from_points`] serves them.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `half_turn_cos` is degenerate; those of
    /// [`BSplineSurface::create_canonical`].
    pub fn ball_patch_from_points(
        &self,
        base_is_rail0: bool,
        v_sharp: Point3,
        p_apex: Point3,
    ) -> Result<Option<BSplineSurface>> {
        if !self.square_walls() {
            return Ok(None);
        }
        let ch = self.half_turn_cos();
        if ch <= MIN_HALF_TURN_COS {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "degenerate half-turn cosine",
            ));
        }
        let sh = (1.0 - ch * ch).max(0.0).sqrt();
        let [v0, v1] = self.wall_contacts();
        let up = self.base_normal * self.round_radius;
        let h = FRAC_1_SQRT_2;
        let w = [1.0, h, 1.0];
        let c_w = [1.0, h, 0.0];
        let s_w = [0.0, h, 1.0];
        // `f = w - s_h c_w`, its `1 - s_h` without cancellation
        let drop = ch * ch / (1.0 + sh);
        let f = [drop, h * drop, 1.0];
        let g = [1.0 + sh, h * (1.0 + sh), 1.0];
        let even = ch / (1.0 + sh);
        let t = [even, h * even, 1.0];
        // each section's weights, one common factor `1 / (1 - s_h)` bringing the arc's to
        // `[1, c_h, 1]`
        let over = |q: [f64; 3]| q.map(|x| x / drop);
        let ww = bernstein_product(&w, &w);
        let side0 = bernstein_product(&ww, &over(f));
        let side1 = bernstein_product(&bernstein_product(&t, &t), &over(g));
        let fgt = bernstein_product(&bernstein_product(&f, &over(g)), &t);

        // the sides' rows: a seam's homogeneous quadratic times that side's factor. The middle
        // row: `(f g C + r w^2 (m_1 + m_2) / 2) t`, homogeneous
        let (n_f, radius) = (self.base_normal, self.corner_radius);
        let [n0, n1] = self.wall_normals;
        let axis = self.axis_origin;
        let along = p_apex - axis;
        let lift = self.round_radius - radius;
        let half = (n0 + n1) * (0.5 * radius / drop);
        let wwt = bernstein_product(&ww, &t);
        let mut rows: [[Vec<f64>; 4]; 3] = Default::default();
        let [row0, row1, row2] = &mut rows;
        for (dir, unit) in [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ]
        .into_iter()
        .enumerate()
        {
            // relative to the ball's first centre's foot, so far from the origin nothing is lost
            let at = |p: Point3| (p - axis).dot(unit);
            let seam = |v: Point3| [at(v + up), h * at(v), at(p_apex)];
            let mut centre = [0.0; 3];
            let mut touch = [0.0; 3];
            for (((c_slot, t_slot), &wk), (&ck, &sk)) in centre
                .iter_mut()
                .zip(&mut touch)
                .zip(&w)
                .zip(c_w.iter().zip(&s_w))
            {
                *c_slot =
                    (along * (wk - ck) + n_f * (self.round_radius * wk - lift * sk)).dot(unit);
                *t_slot = -(half * ck + n_f * (radius / drop * sk)).dot(unit);
            }
            let middle = bernstein_product(&fgt, &centre)
                .iter()
                .zip(&bernstein_product(&wwt, &touch))
                .map(|(x, y)| x + y)
                .collect();
            for (row, value) in [
                (&mut *row0, bernstein_product(&side0, &seam(v0))),
                (&mut *row1, middle),
                (&mut *row2, bernstein_product(&side1, &seam(v1))),
            ] {
                if let Some(slot) = row.get_mut(dir) {
                    *slot = value;
                }
            }
        }
        for (row, factor) in [(row0, &side0), (row1, &fgt), (row2, &side1)] {
            row[3] = bernstein_product(factor, &w);
        }
        let (lightest, heaviest) = rows
            .iter()
            .flat_map(|[_, _, _, wts]| wts)
            .fold((ch, 1.0_f64), |(least, most), &wt| {
                (least.min(wt), most.max(wt))
            });
        let mut fit = 1.0;
        while heaviest * fit > WEIGHT_MAX {
            fit *= 0.5;
        }
        if lightest * fit < WEIGHT_MIN {
            return Ok(None);
        }

        // Control points in u-major order: index = i * 9 + j. The ends of the rows, the arc on
        // `Cr` and the apex, are the given points themselves.
        let tops = [v0 + up, v_sharp + up, v1 + up];
        let mut points = Vec::with_capacity(27);
        let mut weights = Vec::with_capacity(27);
        for (([xs, ys, zs, wts], top), top_w) in rows.iter().zip(tops).zip([1.0, ch, 1.0]) {
            let last = wts.len().saturating_sub(1);
            let mut row: Vec<(Point3, f64)> = xs
                .iter()
                .zip(ys)
                .zip(zs)
                .zip(wts)
                .enumerate()
                .map(|(j, (((x, y), z), wt))| match j {
                    0 => (top, top_w),
                    _ if j == last => (p_apex, *wt),
                    _ => (axis + Vec3::new(x / wt, y / wt, z / wt), *wt),
                })
                .collect();
            if base_is_rail0 {
                row.reverse();
            }
            for (point, weight) in row {
                points.push(point);
                weights.push(weight * fit);
            }
        }
        let knots = [0.0, 1.0];
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 8,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[9, 9],
            u_knots: &knots,
            v_knots: &knots,
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: Some(&weights),
            uv_domain: None,
        })
        .map(Some)
    }

    /// Exact 3D rational quadratic elliptical seam curve along `side` (`0` = `V_1`, `1` = `V_2`)
    /// over `[0, 1]`.
    ///
    /// When `from_wall_to_floor` is `true`, the curve runs from `U_i` (`s = 0`) through control
    /// point `V_i` to `P` (`s = 1`); otherwise from `P` (`s = 0`) through `V_i` to `U_i` (`s = 1`).
    /// Its middle weight is `sqrt((1 + n_i.n_F)/2)`, the half-angle cosine of the
    /// flanking circle's contact normals, reducing to `1/sqrt(2)` for square walls.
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
        let normal = *self.wall_normals.get(side).ok_or_else(|| {
            SolidError::invalid_input(OP_CREATE, "tight-corner seam side must be 0 or 1")
        })?;
        let weights = [1.0, self.seam_weight(normal), 1.0];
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
    /// [`Self::ball_patch_from_points`] and [`Self::patch_for_rails`], parameterized on `[0, 1]` to match [`Self::seam_curve`]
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

    /// Exact piecewise rational cubic UV trim curve of `seam_3d` on a flanking cylindrical round
    /// `cylinder_surface`, parameterized on `seam_3d.natural_interval()` (`[0, 1]`).
    ///
    /// Because `seam_3d` is a planar rational quadratic ellipse lying on a
    /// circular cylinder whose rational parameterization is linear along the ruling and Möbius
    /// across each circular span, its exact UV lift on each span is a rational cubic with
    /// denominator `W(s) (g s + 1)`. The seam is split at the cylinder's knot meridians,
    /// preserving its parameter on both sides. Invert the stored rational form, whose
    /// parameters define these spans, rather than tracing through an analytic surface's
    /// polar converter at their common knot. Certify the lift on `cylinder_surface`
    /// itself. If the seam runs axially past an end section, extend the cylinder exactly,
    /// keeping its existing parameters and trims. The caller must retain that surface.
    /// Returns `Ok(None)` if `cylinder_surface`
    /// does not admit this exact lift within `1e-12 * size`.
    ///
    /// # Errors
    ///
    /// Those of surface evaluation, exact axial extension, curve drop, foot solving,
    /// and curve creation.
    pub fn cylinder_seam_uv_curve(
        k: &Kernel,
        cylinder_surface: &mut Surface,
        seam_3d: &Curve,
        tol: f64,
    ) -> Result<Option<BSplineCurve>> {
        let Some(form) = as_b_spline(k, cylinder_surface)? else {
            return Ok(None);
        };
        let domain = cylinder_surface.natural_uv_domain_with_nurb(k)?;
        let mut knot_sections = Vec::new();
        for direction in [SurfParamType::U, SurfParamType::V] {
            let (knots, _) = form.knots(direction, None)?;
            let (lo, hi) = if direction == SurfParamType::U {
                (domain.min.x, domain.max.x)
            } else {
                (domain.min.y, domain.max.y)
            };
            for knot in knots.into_iter().filter(|&t| t > lo && t < hi) {
                let mut uv = domain.mid();
                if direction == SurfParamType::U {
                    uv.x = knot;
                } else {
                    uv.y = knot;
                }
                knot_sections.push(uv);
            }
        }
        let parameter_surface = Surface::from(form.into_owned());
        // Only the original knots split angular pullbacks. Extending the linear
        // ruling can add an axial knot, which is not a circle-span meridian.
        Self::extend_cylinder_for_seam(k, cylinder_surface, seam_3d, tol)?;
        let parameter_surface = if cylinder_surface.natural_uv_domain_with_nurb(k)? == domain {
            parameter_surface
        } else {
            let Some(form) = as_b_spline(k, cylinder_surface)? else {
                return Ok(None);
            };
            Surface::from(form.into_owned())
        };
        if knot_sections.is_empty() {
            return Self::cylinder_seam_uv_span(
                k,
                cylinder_surface,
                &parameter_surface,
                seam_3d,
                tol,
            );
        }

        // A rational circle's parameter is fractional-linear in the seam's conic
        // parameter only within ONE circle span. Split at every knot's meridian
        // plane before taking that pullback. Intersect in homogeneous coordinates:
        // sum B_i(s) w_i (P_i - K).m = 0, a quadratic, not a fitted UV curve.
        let Some(seam) = seam_3d.b_spline_base() else {
            return Ok(None);
        };
        let canonical = seam.canonical()?;
        let ([p0, p1, p2], [w0, w1, w2]) = (
            canonical.control_points.as_slice(),
            canonical.weights.as_slice(),
        ) else {
            return Ok(None);
        };
        let (_, axis, _) = certified_cylinder(k, cylinder_surface, tol)?;
        let interval = seam_3d.natural_interval();
        let mut breaks = vec![0.0, 1.0];
        for uv in knot_sections {
            let point = parameter_surface.evaluate_point(k, uv)?;
            let normal = parameter_surface.evaluate_normal(
                k,
                uv,
                crate::nurbs::knots::Side::Left,
                crate::nurbs::knots::Side::Left,
            )?;
            let meridian = axis.cross(normal).unitize()?;
            let a = (*p0 - point).dot(meridian) * *w0;
            let b = (*p1 - point).dot(meridian) * *w1;
            let c = (*p2 - point).dot(meridian) * *w2;
            let coefficients = [a, 2.0 * (b - a), a - 2.0 * b + c];
            let scale = coefficients.iter().fold(0.0_f64, |s, x| s.max(x.abs()));
            if scale == 0.0 {
                continue;
            }
            let coefficients = coefficients.map(|x| x / scale);
            for &root in crate::geom::polynomial::solve_quadratic(&coefficients, EFF_ZERO).iter() {
                if root > 0.0 && root < 1.0 {
                    breaks.push(root);
                }
            }
        }
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        if breaks.len() == 2 {
            return Self::cylinder_seam_uv_span(
                k,
                cylinder_surface,
                &parameter_surface,
                seam_3d,
                tol,
            );
        }
        let mut pieces = Vec::new();
        let mut previous = 0.0;
        for end in breaks.into_iter().skip(1) {
            // Restrict the conic by its homogeneous blossom, without the knot
            // snapping of a general curve trim. The original parameter is kept.
            let mut points = Vec::new();
            let mut weights = Vec::new();
            for (s, t) in [(previous, previous), (previous, end), (end, end)] {
                let a = (1.0 - s) * (1.0 - t) * *w0;
                let b = (s + t - 2.0 * s * t) * *w1;
                let c = s * t * *w2;
                let weight = a + b + c;
                points.push((*p0 * a + *p1 * b + *p2 * c) / weight);
                weights.push(weight);
            }
            let piece = rational_span(
                3,
                2,
                &points,
                &weights,
                BSplineCurveForm::Unspecified,
                [interval.evaluate(previous), interval.evaluate(end)],
            )?;
            let Some(lift) = Self::cylinder_seam_uv_span(
                k,
                cylinder_surface,
                &parameter_surface,
                &Curve::from(piece),
                tol,
            )?
            else {
                return Ok(None);
            };
            pieces.push(lift);
            previous = end;
        }
        Ok(Some(BSplineCurve::create_by_joining(&mut pieces, None)?))
    }

    /// A drafted seam can turn back past its wall end before reaching the base apex.
    /// Its positive rational control hull bounds its axial reach. Only extend when the
    /// exact curve's directional extrema leave the current box by more than the drop's
    /// existing tolerance; an in-domain seam keeps its surface and lift bit for bit.
    /// Extend to the hull, rather than a rounded extremum, so the new box encloses the
    /// entire conic. Natural continuation along a cylinder's ruling is exact.
    fn extend_cylinder_for_seam(
        k: &Kernel,
        cylinder: &mut Surface,
        seam: &Curve,
        tol: f64,
    ) -> Result<()> {
        if cylinder.evaluation_domain(k)?.is_none() {
            return Ok(());
        }
        let Some(form) = as_b_spline(k, cylinder)? else {
            return Ok(());
        };
        let domain = form.natural_uv_domain();
        let (end, low_side, high_side) = if form.degree(SurfParamType::U) == 1 {
            (
                Point2::new(domain.max.x, domain.min.y),
                BoxSide::UMin,
                BoxSide::UMax,
            )
        } else if form.degree(SurfParamType::V) == 1 {
            (
                Point2::new(domain.min.x, domain.max.y),
                BoxSide::VMin,
                BoxSide::VMax,
            )
        } else {
            return Ok(());
        };
        let start = form.evaluate_point(domain.min)?;
        let finish = form.evaluate_point(end)?;
        let Some((length, axis)) = (finish - start).length_and_unit() else {
            return Ok(());
        };
        let Some(spline) = seam.b_spline_base() else {
            return Ok(());
        };
        let canonical = spline.canonical()?;
        if !canonical.weights.iter().all(|&w| w > 0.0) {
            return Ok(());
        }
        let (mut low, mut high) = (0.0_f64, length);
        for point in &canonical.control_points {
            let along = (*point - start).dot(axis);
            low = low.min(along);
            high = high.max(along);
        }
        if low >= -tol && high <= length + tol {
            return Ok(());
        }
        let [first, last] = seam.directional_ends(k, &seam.natural_interval(), axis)?;
        let mut sides = Vec::new();
        let mut distance = 0.0_f64;
        if (first - start).dot(axis) < -tol {
            sides.push(low_side);
            distance = distance.max(-low);
        }
        if (last - finish).dot(axis) > tol {
            sides.push(high_side);
            distance = distance.max(high - length);
        }
        if !sides.is_empty() {
            // Do not continue a merely ruled surface as though it were a cylinder.
            certified_cylinder(k, cylinder, tol)?;
            *cylinder = cylinder
                .extended_sides_keeping_parameters(k, &sides, Continuity::Natural, distance)?
                .surface;
        }
        Ok(())
    }

    /// The exact rational cubic pullback within one angular span of the cylinder.
    fn cylinder_seam_uv_span(
        k: &Kernel,
        cylinder_surface: &Surface,
        parameter_surface: &Surface,
        seam_3d: &Curve,
        tol: f64,
    ) -> Result<Option<BSplineCurve>> {
        let curve_ivl = seam_3d.natural_interval();
        let domain = parameter_surface.natural_uv_domain_with_nurb(k)?;
        let dropped = parameter_surface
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
                foot_on_surface(k, parameter_surface, p, Point2::new(guess.x, guess.y))?
            else {
                return Ok(None);
            };
            if let (Some(uv_slot), Some(on_slot)) = (uv_at.get_mut(kk), on.get_mut(kk)) {
                *uv_slot = found;
                *on_slot = p;
            }
        }
        let Some(form) = seam_3d.b_spline_base() else {
            return Ok(None);
        };
        let canonical = form.canonical()?;
        let [w0, w1, w2] = canonical.weights.as_slice() else {
            return Ok(None);
        };
        let ws = [*w0, *w1, *w2];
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

    /// Whether the corner keeps the patch of [`Self::patch_from_points`] for the angle between its
    /// walls, as before #42251:
    ///
    /// * under 28 degrees, where the control points of the ball's surface can turn back on
    ///   themselves by more than the 170 degrees the validity check allows, though the surface
    ///   does not fold. From 28 degrees up they stay under it as the round comes down to the
    ///   upright one's size, so the corner's outward offsets, which tend there, pass too;
    /// * over 178.75 degrees, where the patch is a sliver some hundredths of `r` wide and the two
    ///   surfaces are one: the bend is that of `r` within 1 part in 10000 and the volume
    ///   within 1 in 10^9. With fewer control points to crowd, the patch is refused less often
    ///   when it is offset and extended.
    fn keeps_biquadratic_patch(&self) -> bool {
        let ch = self.half_turn_cos();
        ch < SHARP_CORNER_HALF_TURN_COS || ch > FLAT_CORNER_HALF_TURN_COS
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
        let ball = if derived.keeps_biquadratic_patch() {
            None
        } else {
            derived
                .ball_patch_from_points(base_is_rail0, v_sharp, p_apex)?
                .map(Surface::from)
        };
        // A round some hundred times the upright one crowds the control points of the ball's
        // surface too, until they turn back on themselves at any angle
        let mut surface = match ball {
            Some(ball) if !fails_net_fold_test(k, &ball)? => ball,
            _ => Surface::from(derived.patch_from_points(base_is_rail0, v_sharp, p_apex)?),
        };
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

    /// The chamfer's corner (#12127): the chord surface of [`Self::patch_from_points`], each of
    /// whose sections `U(u) -> P` is the chord of the round's (the conic from the top arc on `Cr`
    /// through the base to `P`). It is ruled from the depth-`R` arc `U_1 -> U_2` on `Cr` straight
    /// to the base apex `P`: an exact oblique cone with its apex at `P`, rational of degree
    /// `(2, 1)`. Where the chamfer's setback `R` on the base passes the corner cylinder's radius
    /// `r`, its rail on the base is the offset of the walls by `R`, which comes to the sharp
    /// corner `P`; the arc's rail on `Cr` stays at depth `R`. Along `U_i -> P` the cone's tangent
    /// plane holds the arc's tangent at `U_i` (along wall `W_i`) and `P - U_i`, so it is the
    /// flanking chamfer's plane: the corner is G1 to both flanks, as the chain it chamfers, and
    /// its rail on `Cr` (the arc) is G1 to the flanks' rails on the walls; it meets `Cr` itself
    /// and the base at sharp edges, as any chamfer meets its faces. At `R = r` it is the right
    /// cone of the chamfer of the arc alone, with its apex on the base.
    ///
    /// `u in [0, 1]` runs from `V_1` to `V_2` as [`Self::patch_for_rails`]; when `base_is_rail0`
    /// is `false`, `v = 0` is the arc and `v = 1` the apex `P`, else the other way round.
    ///
    /// # Errors
    ///
    /// Those of [`Self::sharp_corner`], [`Self::base_apex`], and [`BSplineSurface::create_canonical`].
    pub fn chord_patch_for_rails(&self, base_is_rail0: bool) -> Result<BSplineSurface> {
        let v_sharp = self.sharp_corner()?;
        let p_apex = self.base_apex()?;
        self.chord_patch_from_points(base_is_rail0, v_sharp, p_apex)
    }

    /// [`Self::chord_patch_for_rails`] from an explicit virtual sharp corner `v_sharp` and base
    /// apex `p_apex` derived from the actual support faces.
    ///
    /// # Errors
    ///
    /// Those of [`BSplineSurface::create_canonical`].
    pub fn chord_patch_from_points(
        &self,
        base_is_rail0: bool,
        v_sharp: Point3,
        p_apex: Point3,
    ) -> Result<BSplineSurface> {
        let ch = self.half_turn_cos();
        let [v0, v1] = self.wall_contacts();
        let up = self.base_normal * self.round_radius;
        // the arc on `Cr` at depth `R`: the rational quadratic of the corner turn, weights
        // `[1, c_h, 1]`; the apex row carries the same weights so every `u` section is the
        // straight segment from the arc's point to `P`
        let top_row = [v0 + up, v_sharp + up, v1 + up];
        let wu = [1.0, ch, 1.0];
        // control points in u-major order: index = i * 2 + j
        let mut points = [Point3::default(); 6];
        let mut weights = [0.0_f64; 6];
        let mut slots = points.iter_mut().zip(weights.iter_mut());
        for (&top_p, &w_u) in top_row.iter().zip(&wu) {
            let cols = if base_is_rail0 {
                [p_apex, top_p]
            } else {
                [top_p, p_apex]
            };
            for pt in cols {
                if let Some((p_slot, w_slot)) = slots.next() {
                    *p_slot = pt;
                    *w_slot = w_u;
                }
            }
        }
        let knots = [0.0, 1.0];
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[2, 2],
            u_knots: &knots,
            v_knots: &knots,
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: Some(&weights),
            uv_domain: None,
        })
    }

    /// The chamfer's seam along `side` (`0` = `V_1`, `1` = `V_2`): the straight segment
    /// `U_i -> P` on `[0, 1]` (from `P` when `from_wall_to_floor` is `false`), the section of
    /// [`Self::chord_patch_for_rails`] at that end and a line of the flanking chamfer's plane.
    /// [`Self::patch_seam_uv_curve`] is its trim on the chord patch, pointwise.
    ///
    /// # Errors
    ///
    /// `InvalidInput` if `side > 1`; those of [`Self::base_apex`] and curve creation.
    pub fn chord_seam_curve(&self, side: usize, from_wall_to_floor: bool) -> Result<BSplineCurve> {
        let [u0, u1] = self.wall_rail_ends();
        let u_pt = match side {
            0 => u0,
            1 => u1,
            _ => {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "tight-corner seam side must be 0 or 1",
                ))
            }
        };
        let p_apex = self.base_apex()?;
        if from_wall_to_floor {
            BSplineCurve::create_line_segment(3, u_pt, p_apex)
        } else {
            BSplineCurve::create_line_segment(3, p_apex, u_pt)
        }
    }

    /// Exact 2D UV trim curve of the straight seam `seam_3d` on a flanking chamfer's surface
    /// `flank_surface`, parameterized on `seam_3d.natural_interval()`: the straight UV segment
    /// between the feet of the seam's ends. A chamfer between two planes is ruled between two
    /// parallel straight rails, an affine image of its parameter plane, so a line on it lifts
    /// to a line; the lift is kept only where the surface maps it onto the seam within
    /// `1e-12 * size` at every sample, else `Ok(None)` (the caller then refuses the corner,
    /// and the session falls back to the refusal the chain had without the bridge). The
    /// dropped UV curve only seeds the feet's Newton search; its direction does not matter.
    ///
    /// # Errors
    ///
    /// Those of surface evaluation, curve drop, foot solving, and curve creation.
    pub fn line_seam_uv_curve(
        k: &Kernel,
        flank_surface: &Surface,
        seam_3d: &Curve,
        tol: f64,
    ) -> Result<Option<BSplineCurve>> {
        let curve_ivl = seam_3d.natural_interval();
        let domain = flank_surface.natural_uv_domain_with_nurb(k)?;
        let dropped = flank_surface
            .drop_curve::<NoObject>(k, &domain, seam_3d, &curve_ivl, tol, false, None, true)?;
        let ([drop], false) = (dropped.uv_curves.as_slice(), dropped.max_drop_to_surf > tol) else {
            return Ok(None);
        };
        let mut ends = [Point2::default(); 2];
        for (slot, s_at) in ends.iter_mut().zip([0.0, 1.0]) {
            let guess = drop.evaluate_point(k, drop.natural_interval().evaluate(s_at))?;
            let p = seam_3d.evaluate_point(k, curve_ivl.evaluate(s_at))?;
            let Some(found) = foot_on_surface(k, flank_surface, p, Point2::new(guess.x, guess.y))?
            else {
                return Ok(None);
            };
            *slot = found;
        }
        let [a, b] = ends;
        let line = BSplineCurve::create_line_segment(
            2,
            Point3::new(a.x, a.y, 0.0),
            Point3::new(b.x, b.y, 0.0),
        )?;
        let mut max_coord = 0.0_f64;
        let at_s = [0.0, 0.5, 1.0, 0.25, 0.75, 0.125, 0.875];
        let mut on = [Point3::default(); 7];
        for (slot, &s_at) in on.iter_mut().zip(&at_s) {
            let p = seam_3d.evaluate_point(k, curve_ivl.evaluate(s_at))?;
            max_coord = max_coord.max(p.max_dimension());
            *slot = p;
        }
        let size = 1.0 + max_coord;
        for (&s_at, &want) in at_s.iter().zip(&on) {
            let w_pt = line.evaluate_point(line.natural_interval().evaluate(s_at))?;
            let on_flank = flank_surface.evaluate_point(k, Point2::new(w_pt.x, w_pt.y))?;
            if on_flank.distance(want) > UV_LIFT_REL_TOL * size {
                return Ok(None);
            }
        }
        Ok(Some(line))
    }

    /// [`Self::build_fillet_geom_parts`] for a chamfer: the chord patch
    /// ([`Self::chord_patch_for_rails`]) derived from the four actual support surfaces. The
    /// patch is an exact rational cone, its own definition, so it carries no procedural one.
    ///
    /// # Errors
    ///
    /// Those of support derivation, patch creation and iso-curve extraction.
    #[allow(clippy::too_many_arguments)]
    pub fn build_chord_geom_parts(
        &self,
        k: &Kernel,
        base: &Surface,
        cylinder: &Surface,
        walls: [&Surface; 2],
        base_is_rail0: bool,
        tol: f64,
    ) -> Result<FilletGeomParts> {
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
        let net = derived.chord_patch_from_points(base_is_rail0, v_sharp, p_apex)?;
        let surface = Surface::from(net);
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

    /// Exact closed-form solid volume directly under [`Self::patch`] (bounded laterally by the
    /// vertical planes through `(P, V_1)` and `(P, V_2)` and the cylinder `Cr`):
    /// `(1 / 3) R (r (R - r) tan(theta_0 / 2) + (1 / 2) r^2 theta_0)`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for oblique walls or a degenerate `half_turn_cos`.
    pub fn patch_volume_delta(&self) -> Result<f64> {
        if !self.square_walls() {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "this closed-form volume requires walls perpendicular to the base",
            ));
        }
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
    /// `InvalidInput` for oblique walls or a degenerate `half_turn_cos`.
    pub fn corner_volume_delta(&self) -> Result<f64> {
        if !self.square_walls() {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "this closed-form volume requires walls perpendicular to the base",
            ));
        }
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

/// A rational Bezier patch's control points and weights, `[iu][iv]`.
type Net = Vec<Vec<(Point3, f64)>>;

/// The control points and weights of `s` over its one span on `[0, 1] x [0, 1]`; `None` for any
/// other surface.
fn unit_net(s: &BSplineSurface) -> Option<Net> {
    let form = s.gw_nurb()?;
    let one_span = |knots: &[f64], degree: usize| {
        knots.len() == 2 * (degree + 1)
            && knots.iter().take(degree + 1).all(|&t| t == 0.0)
            && knots.iter().skip(degree + 1).all(|&t| t == 1.0)
    };
    if !one_span(form.u_knots(), form.p()) || !one_span(form.v_knots(), form.q()) {
        return None;
    }
    form.rows()
        .map(|row| {
            row.iter()
                .map(|c| {
                    let w = if c.w == NOW { 1.0 } else { c.w };
                    (w.is_finite() && w > 0.0).then(|| (Point3::new(c.x / w, c.y / w, c.z / w), w))
                })
                .collect()
        })
        .collect()
}

/// `net` with `u` and `v` swapped, then `u` reversed, then `v` reversed, each where asked.
fn turned(net: &Net, [swap, reverse_u, reverse_v]: [bool; 3]) -> Net {
    let mut rows = net.clone();
    if swap {
        let columns = net.first().map_or(0, Vec::len);
        rows = (0..columns)
            .map(|j| net.iter().filter_map(|row| row.get(j).copied()).collect())
            .collect();
    }
    if reverse_u {
        rows.reverse();
    }
    if reverse_v {
        for row in &mut rows {
            row.reverse();
        }
    }
    rows
}

/// The corner whose ball's surface ([`TightCornerSpec::ball_patch_from_points`], `v = 0` on the
/// arc) has the net `net`, read off the arc's three points and the apex and then proved: the net
/// made again from it agrees in every point and weight, to the rounding of its coordinates where
/// it lies and [`SAME_NET_REL_TOL`] of the corner's size. `None` for any other net.
fn corner_of_ball_patch(net: &Net) -> Option<TightCornerSpec> {
    let [first, middle, last] = net.as_slice() else {
        return None;
    };
    if net.iter().any(|row| row.len() != 9) {
        return None;
    }
    let (&(from, scale), &(sharp, middle_w), &(to, _)) =
        (first.first()?, middle.first()?, last.first()?);
    let &(apex, _) = first.last()?;
    // the arc of weights `[1, c_h, 1]`: its tangents' length is `r s_h / c_h`
    let ch = middle_w / scale;
    if ch.is_nan() || ch <= MIN_HALF_TURN_COS || ch >= 1.0 - MIN_TURN_DROP {
        return None;
    }
    let sh = (1.0 - ch * ch).sqrt();
    let radius = (from - sharp).length() * ch / sh;
    let inward = ((from - sharp) + (to - sharp)).unitize().ok()?;
    let centre = sharp + inward * (radius / ch);
    let axis = (from - sharp).cross(to - sharp).unitize().ok()?;
    // the base's normal points from the apex's side to the arc's, `R` up the axis
    let rise = (centre - apex).dot(axis);
    let (normal, round_radius) = if rise > 0.0 {
        (axis, rise)
    } else {
        (-axis, -rise)
    };
    let walls = [
        (centre - from).unitize().ok()?,
        (centre - to).unitize().ok()?,
    ];
    let spec = TightCornerSpec::new(
        centre - normal * round_radius,
        normal,
        walls,
        radius,
        round_radius,
    )
    .ok()?;
    let made = spec
        .ball_patch_from_points(false, spec.sharp_corner().ok()?, spec.base_apex().ok()?)
        .ok()??;
    // a rounding of the points it is read from grows by up to `1 / (s_h c_h)` in the corner's
    // centre and radii
    let away = net
        .iter()
        .flatten()
        .fold(0.0_f64, |m, (p, _)| m.max(p.max_dimension()));
    let allowed = SAME_NET_REL_TOL * (round_radius / ch) + SAME_NET_ROUNDOFF * away / (sh * ch);
    let made = unit_net(&made)?;
    let &(_, made_scale) = made.first()?.first()?;
    let same = made
        .iter()
        .flatten()
        .zip(net.iter().flatten())
        .all(|((p, w), (q, v))| {
            (v / scale - w / made_scale).abs() <= SAME_NET_REL_TOL * (w / made_scale)
                && p.distance(*q) <= allowed
        });
    same.then_some(spec)
}

/// The offset by `distance` along its normal `S_u x S_v` of `surface`, where that is the surface
/// a ball of radius `r` rolls out at a tight corner ([`TightCornerSpec::ball_patch_from_points`],
/// in any of the parameter square's turns; #42251): the surface of the ball of radius `r'` that
/// keeps the same centres, exactly, in the same parameters. The rounds beside it and the base
/// offset with it, so it is the ball's surface for the corner of radii `r'` and `R + r' - r` on
/// the base moved as far. It is read off the net, since a body made from its record holds no
/// more. `None` for any other surface, and where the ball shrinks to `tol` or under: such an
/// offset folds or collapses, which the face's own offset names.
///
/// # Errors
///
/// Those of making the patch.
pub fn offset_ball_patch(
    surface: &BSplineSurface,
    distance: f64,
    tol: f64,
) -> Result<Option<BSplineSurface>> {
    let degrees = surface.gw_nurb().map(|form| (form.p(), form.q()));
    if !matches!(degrees, Some((2, 8) | (8, 2))) {
        return Ok(None);
    }
    let Some(net) = unit_net(surface) else {
        return Ok(None);
    };
    let swap = degrees == Some((8, 2));
    let found = [[false, false], [true, false], [false, true], [true, true]]
        .into_iter()
        .map(|[u, v]| [swap, u, v])
        .find_map(|turn| corner_of_ball_patch(&turned(&net, turn)).map(|spec| (turn, spec)));
    let Some((turn, spec)) = found else {
        return Ok(None);
    };
    // The patch's own normal along its arc: `S_u` runs from wall 0 to wall 1 and `S_v` down to
    // the base, and the ball lies on the walls' side. Each swap and each reversal turns it over
    let [n0, n1] = spec.wall_normals;
    let inward = n0 + n1;
    let normal = (n0 - n1).cross(-spec.base_normal);
    let turned_over = turn.iter().filter(|&&t| t).count() % 2 == 1;
    let towards_ball = (normal.dot(inward) > 0.0) != turned_over;
    let towards = if towards_ball { distance } else { -distance };
    let radius = spec.corner_radius - towards;
    if radius.is_nan() || radius <= tol {
        return Ok(None);
    }
    let moved = TightCornerSpec::new(
        spec.axis_origin + spec.base_normal * towards,
        spec.base_normal,
        spec.wall_normals,
        radius,
        spec.round_radius - towards,
    )?;
    let made = moved.ball_patch_from_points(false, moved.sharp_corner()?, moved.base_apex()?)?;
    let Some(net) = made.as_ref().and_then(unit_net) else {
        return Ok(None);
    };
    // the turn back: the reversals first, then the swap, which hands each to the other parameter
    let [_, reverse_u, reverse_v] = turn;
    let back = if swap {
        [swap, reverse_v, reverse_u]
    } else {
        turn
    };
    let net = turned(&net, back);
    let (points, weights): (Vec<_>, Vec<_>) = net.iter().flatten().copied().unzip();
    let (u_degree, v_degree) = if swap { (8, 2) } else { (2, 8) };
    let knots = [0.0, 1.0];
    BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree,
        v_degree,
        control_points: &points,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &[u_degree + 1, u_degree + 1],
        v_multiplicities: &[v_degree + 1, v_degree + 1],
        u_knots: &knots,
        v_knots: &knots,
        knot_type: KnotType::PiecewiseBezierKnots,
        weights: Some(&weights),
        uv_domain: None,
    })
    .map(Some)
}
