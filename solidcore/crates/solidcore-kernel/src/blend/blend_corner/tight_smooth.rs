//! Exact rational tight-corner fans beside one or two cylindrical walls.
//!
//! Upstream: none. Horizontal circles touch the real offset line and circle.
//! Their normals use stereographic interpolation, weighted by the square roots
//! of the endpoint offset radii. Clearing denominators gives degree (2,10).
//!
//! At height `h`, the round profile displaces both walls by `q`, with
//! `(q-R)^2+(h-R)^2=R^2`. Choose a circle of radius `d-q` tangent to that
//! offset line and offset cylinder, with centre `M` and radial unit vector `N`.
//! The fan is `S=M-(d-q)N+h*nF`. Its two boundary curves lie on the actual
//! flank cylinder and torus. The horizontal circle tangent is a tangent of
//! each flank, and the other tangent is their shared boundary derivative:
//! their tangent planes agree along the complete seams. At the top the
//! offset derivative vanishes, so the fan meets the original tip cylinder
//! vertically. At its floor pole the height derivative vanishes.
//!
//! The angular interpolation uses `sqrt((B+sR)/(B+sr))`, the real offset
//! radii's square-root ratio. As `B` tends to infinity this tends to one,
//! `d=r+(R-r)q/R`, and the circle family becomes the existing planar fan.
//! Actual planar supports continue to use their original arithmetic.
//!
//! Between two cylindrical walls (#20175) the same circles touch two offset cylinders. A
//! circle of radius `d-q` touching both wall offsets by `q` has its centre `M` on both wall
//! offsets by `d`, so for every `q` the centres run along one conic, whose foci are the two
//! axes `C1`, `C2`. With `L=|C2-C1|`, `e=s1*s2` and `K=B2-e*B1`, and `f` the angle at `C1`
//! from `C2` to `M`,
//!
//! `|M-C1| = (L²-K²)/(2(e*K+L*cos f))`, and `tan(f2/2) = |K+eL|/(|K-eL| tan(f/2))`
//!
//! for the direction `f2` of `M-C2` on a hyperbola (`L>|K|`; the inverse factor on an
//! ellipse). Both unit normals are therefore squares of half-angle vectors linear in one
//! parameter, and the interpolation between them gives degree (2,10) again. The parameter's
//! weight is the one that puts the middle circle at `d=(r+R)/2`.
//!
//! Deviations: no surface fit, internal vertex or crease. No recursion.

use crate::blend::blend_corner::patch::rational_span;
use crate::blend::blend_corner::tight_spec::{
    CylindricalCornerOffsets, OffsetWalls, RoundWall, TightCornerSpec, TightCornerSupports,
};
use crate::blend::fillet_exact::rational::FilletGeomParts;
use crate::error::{Result, SolidError};
use crate::eval::sphere::curve_on_sphere;
use crate::eval::Curve as RecordCurve;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::math::gamma;
use crate::offset::construction::bernstein::{Bernstein2, Binomials, Bounded};
use crate::surface::procedural_blend::corner::CornerDefinition;
use crate::surface::surface::Surface;
use crate::topology::{edge, Brep, EdgeId};

const OP: &str = "blend::blend_corner::tight_smooth";
const ROW: usize = 11;

fn refuse(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn polynomial(du: usize, dv: usize, values: Vec<f64>) -> Result<Bounded> {
    Ok(Bounded::exact(Bernstein2::new(du, dv, values)?))
}

fn positive(polynomial: &Bounded) -> bool {
    polynomial.is_finite() && polynomial.f.min_coefficient() > polynomial.err
}

fn finite(point: Point3) -> bool {
    point.x.is_finite() && point.y.is_finite() && point.z.is_finite()
}

struct FanNet {
    points: Vec<Point3>,
    weights: Vec<f64>,
}

/// The circles of a fan as polynomials of the profile parameter `v` (centres and radii) and
/// of `u` across the fan (their points), over the axes `e0`, `e1` in the base.
struct Sections {
    /// The circles' centres over `center_den`: `origin*den + x*e0 + y*e1`.
    origin: Point3,
    axes: [Vec3; 2],
    center: [Bounded; 2],
    /// What both numbers of `center` are still multiplied by.
    reach: f64,
    center_den: Bounded,
    /// The circles' radii over `center_den` and the profile's denominator.
    radius_num: Bounded,
    /// The outward unit vector of the circles' points over `circle_den`.
    circle: [Bounded; 2],
    circle_den: Bounded,
    /// The tip's three control directions, in the order of `u`.
    tip: [Vec3; 3],
    /// The size of the numbers these come from, for their rounding.
    extent: f64,
}

/// A half-angle vector linear in `gamma`, as its two ends.
type HalfAngle = [[f64; 2]; 2];

/// `gamma=v^2/F`, `1-gamma=E/F` with `F` the profile's denominator: a linear polynomial in
/// `gamma` in the profile parameter, times `F`.
fn along_profile([a, b]: [f64; 2]) -> Result<Bounded> {
    let w = core::f64::consts::FRAC_1_SQRT_2;
    polynomial(0, 2, vec![a, a * w, b])
}

/// The radius polynomial's factor over `(1-gamma)`, on the profile: the radius times its
/// denominator has degree three in `gamma` and vanishes at the floor contact.
fn radius_on_profile(section: &Bounded, bi: &Binomials) -> Result<Bounded> {
    let [a0, a1, a2, a3] = section.f.coefficients() else {
        return Err(refuse("unexpected smooth fan radius degree"));
    };
    // P is the exact offset intersection. Only the rounding of this identity
    // may be removed when factoring its known endpoint zero.
    if a3.abs() > section.err {
        return Err(refuse(
            "smooth fan section does not close at the real floor contact",
        ));
    }
    let g = [*a0, 1.5 * *a1, 3.0 * *a2];
    let magnitude = g.iter().copied().fold(0.0_f64, |a, b| a.max(b.abs()));
    let g_error = 3.0 * section.err + gamma(4) * magnitude;
    if g.iter().any(|a| !a.is_finite() || *a <= g_error) {
        return Err(refuse(
            "smooth fan circle radius is not positive before the floor",
        ));
    }
    let q = polynomial(0, 2, vec![0.0, 0.0, 1.0])?;
    let complement = along_profile([1.0, 0.0])?;
    let mut gv = complement
        .mul(&complement, bi)?
        .scale(g[0])
        .add(&complement.mul(&q, bi)?.scale(2.0 * g[1]), bi)?
        .add(&q.mul(&q, bi)?.scale(g[2]), bi)?;
    // E+Q=F has coefficients at most one. Thus replacing G's three
    // coefficients by their rounding enclosures adds at most g_error here.
    gv.err = (gv.err + g_error) * (1.0 + gamma(4));
    complement.mul(&gv, bi)
}

/// The circles between one plane and one cylinder, from the plane to the cylinder.
fn plane_sections(
    offsets: &CylindricalCornerOffsets,
    plane_side: usize,
    normal: Vec3,
    round: RoundWall,
    bi: &Binomials,
) -> Result<Sections> {
    let frame = offsets.frame();
    let r = frame.corner_radius;
    let big_r = frame.round_radius;
    let curved_normal = frame
        .wall_normals
        .get(1 - plane_side)
        .copied()
        .ok_or_else(|| refuse("invalid cylindrical wall side"))?;
    let cosine = normal.dot(curved_normal);
    let transverse = curved_normal - normal * cosine;
    let tangent = transverse.unitize()?;
    let t0 = transverse.length() / (1.0 + cosine);
    let RoundWall {
        origin: center,
        radius,
        side,
    } = round;
    let apex = offsets.join_at_offset(big_r)?;
    let end_normal = (apex - center).unitize()? * side;
    let t1 = tangent.dot(end_normal) / (1.0 + normal.dot(end_normal));
    let beta = (t1 - t0) / (1.0 + t0 * t1);
    let rho0 = radius + side * r;
    let rho1 = radius + side * big_r;
    let omega = (rho1 / rho0).sqrt();
    let distance = (center - (frame.axis_origin - normal * r)).dot(normal);
    if !(t0.is_finite()
        && t0 > 0.0
        && t1.is_finite()
        && t1 > 0.0
        && rho0.is_finite()
        && rho0 > 0.0
        && rho1.is_finite()
        && rho1 > 0.0
        && omega.is_finite()
        && omega > 0.0
        && -(distance + side * radius) * beta > 0.0)
    {
        return Err(refuse(
            "smooth fan centres do not advance on one minor branch",
        ));
    }
    // In gamma=q/R, t=N/D and d=((H+sB)D²+(H-sB)N²)/(2N²).
    // The derivative has sign -(H+sB)*beta. Also a*2N²=(1-gamma)G,
    // where G is quadratic. Rounded Bernstein algebra proves G>0.
    let ng = polynomial(0, 1, vec![t0 * omega, t0 + beta])?;
    let dg = polynomial(0, 1, vec![omega, 1.0 - t0 * beta])?;
    if !positive(&ng) || !positive(&dg) {
        return Err(refuse("smooth fan angle leaves the open minor arc"));
    }
    let ng2 = ng.mul(&ng, bi)?;
    let dg2 = dg.mul(&dg, bi)?;
    let ddg = ng2.scale(2.0);
    let dng = dg2
        .scale(distance + side * radius)
        .add(&ng2.scale(distance - side * radius), bi)?;
    let gamma_poly = polynomial(0, 1, vec![0.0, 1.0])?;
    let ag = dng.sub(&ddg.mul(&gamma_poly, bi)?.scale(big_r), bi)?;
    // gamma=v²/F, h=R(1-v)²/F. The azimuth parameter is
    // lambda=gamma/[omega*(1-gamma)+gamma]. No measured volume enters it.
    let n = along_profile([t0 * omega, t0 + beta])?;
    let d = along_profile([omega, 1.0 - t0 * beta])?;
    let nn = n.mul(&n, bi)?;
    let dd = d.mul(&d, bi)?;
    let nd = n.mul(&d, bi)?;
    let center_den = nn.scale(2.0);
    let cx = dd.sub(&nn, bi)?;
    let cy = nd.scale(2.0);
    let radius_num = radius_on_profile(&ag, bi)?;
    let u = polynomial(1, 0, vec![0.0, 1.0])?;
    let uu = u.mul(&u, bi)?;
    let un = uu.mul(&nn, bi)?;
    let circle_den = dd.add(&un, bi)?;
    let circle_x = dd.sub(&un, bi)?;
    let circle_y = u.mul(&nd, bi)?.scale(2.0);
    Ok(Sections {
        origin: center,
        axes: [normal, tangent],
        center: [cx, cy],
        reach: distance + side * radius,
        center_den,
        radius_num,
        circle: [circle_x, circle_y],
        circle_den,
        tip: [normal, normal + tangent * t0, curved_normal],
        extent: center.max_dimension() + radius,
    })
}

/// The unit half-angle vector of a direction in the upper half plane.
fn half_angle(x: f64, y: f64) -> Result<[f64; 2]> {
    let length = (x * x + y * y).sqrt();
    let (c, s) = (x / length, y / length);
    let (a, b) = if c >= 0.0 { (1.0 + c, s) } else { (s, 1.0 - c) };
    let norm = (a * a + b * b).sqrt();
    if !(norm.is_finite() && norm > 0.0 && s > 0.0) {
        return Err(refuse(
            "smooth fan centre lies on the line of its walls' axes",
        ));
    }
    Ok([a / norm, b / norm])
}

fn cross2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// The circles between two cylinders, from the first to the second (#20175). The module's
/// text has the conic their centres run along.
fn round_sections(
    offsets: &CylindricalCornerOffsets,
    [first, second]: [RoundWall; 2],
    bi: &Binomials,
) -> Result<Sections> {
    let frame = offsets.frame();
    let r = frame.corner_radius;
    let big_r = frame.round_radius;
    let apart = second.origin - first.origin;
    let length = apart.length();
    let axis = apart.unitize()?;
    let across = offsets.branch();
    let toward = |offset: f64| -> Result<[f64; 2]> {
        let arm = offsets.join_at_offset(offset)? - first.origin;
        half_angle(arm.dot(axis), arm.dot(across))
    };
    let start = toward(r)?;
    let middle = toward(0.5 * (r + big_r))?;
    let end = toward(big_r)?;
    let omega = cross2(middle, end) / cross2(start, middle);
    let same = first.side * second.side;
    let k = second.radius - same * first.radius;
    let spread = (length - k) * (length + k);
    // A focus inside the curve's bend: the hyperbola of L>|K| or the ellipse of L<|K|.
    let hyperbola = spread > 0.0;
    let turn = if hyperbola { 1.0 } else { -1.0 };
    let spread = spread.abs();
    let (near, far) = ((same * k + length) * turn, (same * k - length) * turn);
    if !(omega.is_finite() && omega > 0.0 && spread.is_finite() && spread > 0.0) {
        return Err(refuse(
            "smooth fan centres do not advance on one minor branch",
        ));
    }
    // What rounding of the walls' own numbers can move in a coefficient below.
    let extent = length + k.abs() + first.radius + second.radius + big_r;
    let input = gamma(64) * (1.0 + omega * omega) * extent;
    let widen = |mut p: Bounded, by: f64| {
        p.err += by;
        p
    };
    let sums = |d: &Bounded, n: &Bounded| -> Result<[Bounded; 3]> {
        let (dd, nn) = (d.mul(d, bi)?, n.mul(n, bi)?);
        Ok([dd.add(&nn, bi)?, dd.sub(&nn, bi)?, d.mul(n, bi)?.scale(2.0)])
    };
    let denominator = |d: &Bounded, n: &Bounded| -> Result<Bounded> {
        let sum = d
            .mul(d, bi)?
            .scale(2.0 * near)
            .add(&n.mul(n, bi)?.scale(2.0 * far), bi)?;
        Ok(widen(sum, input))
    };
    let angle: HalfAngle = [[omega * start[0], end[0]], [omega * start[1], end[1]]];

    // The radius d-q over the centre's denominator, in gamma=q/R.
    let [dg, ng] = [
        polynomial(0, 1, angle[0].to_vec())?,
        polynomial(0, 1, angle[1].to_vec())?,
    ];
    let wg = denominator(&dg, &ng)?;
    let [square, _, _] = sums(&dg, &ng)?;
    let q = polynomial(0, 1, vec![0.0, big_r])?;
    let section = square
        .scale(first.side * spread)
        .sub(&wg.scale(first.side * first.radius), bi)?
        .sub(&wg.mul(&q, bi)?, bi)?;
    let radius_num = radius_on_profile(&widen(section, input * extent), bi)?;

    let [d, n] = [along_profile(angle[0])?, along_profile(angle[1])?];
    let center_den = denominator(&d, &n)?;
    let [_, cx, cy] = sums(&d, &n)?;
    // The half angles of both walls' normals towards the ball, on the same side.
    let (plus, minus) = ((k + same * length).abs(), (k - same * length).abs());
    let other: HalfAngle = if hyperbola {
        [angle[1].map(|v| v * minus), angle[0].map(|v| v * plus)]
    } else {
        [angle[0].map(|v| v * plus), angle[1].map(|v| v * minus)]
    };
    let facing = |[x, y]: HalfAngle, side: f64| {
        if side > 0.0 {
            [x, y]
        } else {
            [y.map(|v| -v), x]
        }
    };
    let one = facing(angle, first.side);
    let two = facing(other, second.side);
    let dot = one[0][0] * two[0][0] + one[1][0] * two[1][0];
    let size = (two[0][0] * two[0][0] + two[1][0] * two[1][0]).sqrt();
    let scale = omega / size * if dot < 0.0 { -1.0 } else { 1.0 };
    if !(scale.is_finite() && scale != 0.0) {
        return Err(refuse("smooth fan angle leaves the open minor arc"));
    }
    let from = polynomial(1, 0, vec![1.0, 0.0])?;
    let to = polynomial(1, 0, vec![0.0, 1.0])?;
    let mix = |a: [f64; 2], b: [f64; 2]| -> Result<Bounded> {
        let b = b.map(|v| v * scale);
        from.mul(&along_profile(a)?, bi)?
            .add(&to.mul(&along_profile(b)?, bi)?, bi)
    };
    let [circle_den, circle_x, circle_y] = sums(&mix(one[0], two[0])?, &mix(one[1], two[1])?)?;
    let [n0, n1] = frame.wall_normals;
    Ok(Sections {
        origin: first.origin,
        axes: [axis, across],
        center: [
            widen(cx.scale(spread), input * extent),
            widen(cy.scale(spread), input * extent),
        ],
        reach: 1.0,
        center_den,
        radius_num,
        circle: [circle_x, circle_y],
        circle_den,
        tip: [n0, (n0 + n1) / (1.0 + n0.dot(n1)), n1],
        extent: first.origin.max_dimension() + second.origin.max_dimension() + extent,
    })
}

/// Positive section radii and weights, and strictly advancing centres, certify
/// a simple inward-moving circle family collapsing only at its floor contact.
fn fan_net(offsets: &CylindricalCornerOffsets) -> Result<FanNet> {
    let frame = offsets.frame();
    let r = frame.corner_radius;
    let big_r = frame.round_radius;
    let apex = offsets.join_at_offset(big_r)?;
    let bi = Binomials::new();
    let (sections, reversed) = match offsets.walls() {
        OffsetWalls::PlaneAndRound {
            plane_side,
            plane_normal,
            round,
        } => (
            plane_sections(offsets, plane_side, plane_normal, round, &bi)?,
            plane_side == 1,
        ),
        OffsetWalls::Rounds(walls) => (round_sections(offsets, walls, &bi)?, false),
    };
    let Sections {
        origin,
        axes: [e0, e1],
        center: [cx, cy],
        reach,
        center_den,
        radius_num,
        circle: [circle_x, circle_y],
        circle_den,
        tip,
        extent,
    } = sections;
    let profile = along_profile([1.0, 1.0])?;
    let h = polynomial(0, 2, vec![big_r, 0.0, 0.0])?;
    let weight = center_den.mul(&profile, &bi)?.mul(&circle_den, &bi)?;
    if !positive(&weight) || weight.f.degrees() != (2, 10) {
        return Err(refuse("smooth fan has no positive homogeneous denominator"));
    }
    let component = |c: f64, x: f64, y: f64, up: f64| -> Result<Bounded> {
        let centre = center_den
            .scale(c)
            .add(&cx.scale(reach * x), &bi)?
            .add(&cy.scale(reach * y), &bi)?;
        let radial = circle_x.scale(x).add(&circle_y.scale(y), &bi)?;
        centre
            .mul(&profile, &bi)?
            .mul(&circle_den, &bi)?
            .sub(&radius_num.mul(&radial, &bi)?, &bi)?
            .add(
                &h.mul(&center_den, &bi)?.mul(&circle_den, &bi)?.scale(up),
                &bi,
            )
    };
    let x = component(origin.x, e0.x, e1.x, frame.base_normal.x)?;
    let y = component(origin.y, e0.y, e1.y, frame.base_normal.y)?;
    let z = component(origin.z, e0.z, e1.z, frame.base_normal.z)?;
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return Err(refuse("non-finite smooth fan control net"));
    }
    let mut points = Vec::new();
    let mut weights = Vec::new();
    let top = frame.base_normal * big_r;
    let numerator_error = x.err + y.err + z.err;
    let denominator_error = weight.err;
    let frame_roundoff = gamma(128) * (1.0 + frame.axis_origin.max_dimension() + extent + big_r);
    for (index, (((&x, &y), &z), &weight)) in
        x.f.coefficients()
            .iter()
            .zip(y.f.coefficients())
            .zip(z.f.coefficients())
            .zip(weight.f.coefficients())
            .enumerate()
    {
        let row = index / ROW;
        let column = index % ROW;
        let computed = Point3::new(x / weight, y / weight, z / weight);
        let mut point = computed;
        // Preserve boundary anchors exactly, at arithmetic rounding only.
        if column == 0 {
            let radial = tip
                .get(row)
                .ok_or_else(|| refuse("unexpected smooth fan transverse degree"))?;
            point = frame.axis_origin - *radial * r + top;
        } else if column == ROW - 1 {
            point = apex;
        }
        let rounding = (numerator_error + 3.0 * computed.max_dimension() * denominator_error)
            / (weight - denominator_error)
            + frame_roundoff;
        if !finite(point) || !rounding.is_finite() {
            return Err(refuse("non-finite smooth fan point"));
        }
        if point.distance(computed) > rounding.min(offsets.tolerance()) {
            return Err(refuse(
                "smooth fan boundary anchors disagree beyond arithmetic rounding",
            ));
        }
        points.push(point);
        weights.push(weight);
    }
    // Only the weights' ratios matter. A common power of two brings the largest into
    // (1/2, 1] without rounding, inside the range a spline's weights may have.
    let mut largest = weights.iter().copied().fold(0.0_f64, f64::max);
    if !(largest.is_finite() && largest > 0.0) {
        return Err(refuse("smooth fan has no positive finite weight"));
    }
    let mut scale = 1.0_f64;
    while largest > 1.0 {
        largest *= 0.5;
        scale *= 0.5;
    }
    while largest <= 0.5 {
        largest *= 2.0;
        scale *= 2.0;
    }
    for weight in &mut weights {
        *weight *= scale;
    }
    if reversed {
        points = points.chunks_exact(ROW).rev().flatten().copied().collect();
        weights = weights.chunks_exact(ROW).rev().flatten().copied().collect();
    }
    Ok(FanNet { points, weights })
}

impl CylindricalCornerOffsets {
    /// Exact smooth fan, using the planar fan's existing floor/top rail order.
    ///
    /// # Errors
    /// Missing positivity certificates or failure to construct the NURBS.
    pub fn smooth_patch(&self, base_is_rail0: bool) -> Result<BSplineSurface> {
        let FanNet {
            mut points,
            mut weights,
        } = fan_net(self)?;
        if base_is_rail0 {
            for row in points.chunks_exact_mut(ROW) {
                row.reverse();
            }
            for row in weights.chunks_exact_mut(ROW) {
                row.reverse();
            }
        }
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 10,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[11, 11],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: Some(&weights),
            uv_domain: None,
        })
    }

    /// Exact side of the rational fan, from the wall rail to P or reversed.
    ///
    /// # Errors
    /// Invalid side, missing certificate or failure to construct the curve.
    pub fn seam_curve(&self, side: usize, from_wall_to_floor: bool) -> Result<BSplineCurve> {
        if side > 1 {
            return Err(refuse("smooth fan side must be zero or one"));
        }
        let FanNet { points, weights } = fan_net(self)?;
        let mut points: Vec<_> = points.into_iter().skip(side * 2 * ROW).take(ROW).collect();
        let mut weights: Vec<_> = weights.into_iter().skip(side * 2 * ROW).take(ROW).collect();
        if !from_wall_to_floor {
            points.reverse();
            weights.reverse();
        }
        rational_span(
            3,
            10,
            &points,
            &weights,
            BSplineCurveForm::Unspecified,
            [0.0, 1.0],
        )
    }

    /// Builds the same corner definition/record as the planar fan. Actual wall
    /// kinds select the construction without changing the old planar numbers.
    ///
    /// # Errors
    /// Invalid supports, missing certificate or failure to extract the rails.
    #[allow(clippy::too_many_arguments)]
    pub fn build_smooth_geom_parts(
        &self,
        k: &Kernel,
        base: &Surface,
        tip: &Surface,
        walls: [&Surface; 2],
        base_is_rail0: bool,
        tol: f64,
    ) -> Result<FilletGeomParts> {
        let frame = self.frame();
        let TightCornerSupports::Cylindrical(derived) = TightCornerSpec::derive_support_geometry(
            k,
            base,
            tip,
            walls,
            frame.round_radius,
            frame.base_normal,
            frame.wall_normals,
            tol,
        )?
        else {
            return Err(refuse("smooth fan needs a cylindrical wall"));
        };
        let mut surface = Surface::from(derived.smooth_patch(base_is_rail0)?);
        let definition = CornerDefinition::tight_corner(k, base, tip, walls, derived.frame(), tol)?;
        surface.set_corner_definition(definition);
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let a = surface
            .create_iso_parametric_curve(k, SurfParamType::V, domain.min.y, 0.0, None, false)?
            .curve;
        let b = surface
            .create_iso_parametric_curve(k, SurfParamType::V, domain.max.y, 0.0, None, false)?
            .curve;
        let intervals = [Some(a.natural_interval()), Some(b.natural_interval())];
        Ok(FilletGeomParts {
            surface,
            rails: [a, b],
            rail_intervals: intervals,
            center_line: None,
        })
    }
}

/// Rounding in a coordinate subtraction and dot product, not a geometry budget.
fn coordinate_roundoff(point: Point3, origin: Point3) -> f64 {
    gamma(64) * (1.0 + point.max_dimension() + origin.max_dimension())
}

/// Certifies a circular flank of less than one turn on its entire rational control net, and
/// returns its length.
///
/// The weights are positive and the control points wind one way round the centre, each by less
/// than half a turn. A line through the centre crosses the curve no more often than it crosses
/// that polygon, so the curve winds the same way, without turning back.
///
/// # Errors
/// Those of topology lookup, trimming, conversion and evaluation. `Ok(None)` when
/// any circle or winding certificate is absent.
#[allow(clippy::too_many_arguments)]
pub fn circular_flank_length(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    center: Point3,
    radius: f64,
    normal: Vec3,
    tol: f64,
) -> Result<Option<f64>> {
    if !(finite(center)
        && finite(normal)
        && radius.is_finite()
        && radius > 0.0
        && tol.is_finite()
        && tol > 0.0)
    {
        return Ok(None);
    }
    let normal = normal.unitize()?;
    let Some(trimmed) = edge::create_trimmed_nurbs_curve(k, target, edge_id)? else {
        return Ok(None);
    };
    let Some(form) = trimmed.bspline_part(k)? else {
        return Ok(None);
    };
    if form.dim() != 3 {
        return Ok(None);
    }
    let Some(nurb) = form.nurb.as_ref() else {
        return Ok(None);
    };
    let (points, weights) = form.control_polygon()?;
    if points.len() < 2 || (!weights.is_empty() && weights.len() != points.len()) {
        return Ok(None);
    }
    if weights
        .iter()
        .any(|weight| !weight.is_finite() || *weight <= 0.0)
    {
        return Ok(None);
    }
    let mut previous: Option<(Vec3, f64)> = None;
    let mut angle = 0.0_f64;
    for &point in &points {
        if !finite(point) {
            return Ok(None);
        }
        let rounding = coordinate_roundoff(point, center);
        let relative = point - center;
        if !rounding.is_finite() || relative.dot(normal).abs() > rounding {
            return Ok(None);
        }
        if let Some((before, before_rounding)) = previous {
            let turn = before.cross(relative).dot(normal);
            let error = rounding * before.length() + before_rounding * relative.length();
            // The first step sets the way round.
            if turn.abs() <= error || turn * angle < 0.0 {
                return Ok(None);
            }
            angle += crate::math::det::atan2(turn, before.dot(relative));
        }
        previous = Some((relative, rounding));
    }
    let angle = angle.abs();
    if !(angle.is_finite() && angle > 0.0 && angle < core::f64::consts::TAU) {
        return Ok(None);
    }
    let homogeneous: Vec<[f64; 4]> = nurb
        .cpts()
        .iter()
        .map(|point| {
            [
                point.x,
                point.y,
                point.z,
                if weights.is_empty() { 1.0 } else { point.w },
            ]
        })
        .collect();
    let record = RecordCurve::RationalSpline {
        knots: nurb.knots().to_vec(),
        homogeneous,
    };
    // Zero geometric allowance: this is an identity check with only the sphere
    // certificate's own arithmetic rounding, not a wider circle-fitting tolerance.
    if curve_on_sphere(&record, center.to_array(), radius, 0.0).is_err() {
        return Ok(None);
    }
    let length = radius * angle;
    Ok((length.is_finite() && length > 0.0).then_some(length))
}
