//! The definition a certified offset sheet keeps: `S + d n` of its base, the bound its net is
//! certified within, and how the net's parameters reach the base's.
//!
//! | Rust                         | Role                                              |
//! |------------------------------|---------------------------------------------------|
//! | [`OffsetDefinition`]         | the offset sheet's definition: base, distance, bound, map |
//! | [`certified_sheet_surface`]  | the surface of a certified sheet, its definition kept |
//! | [`OffsetDefinition::evaluate_definition_partials`] | `S + d n` and its partials |
//! | [`OffsetDefinition::to_record`], [`OffsetDefinition::from_record`], [`OffsetDefinition::recertify`] | the record, and the net certified again on read |
//!
//! **The definition.** A certified sheet `G` (`offset::construction::sheets`) is a bicubic
//! B-spline within `bound` of `O(u, v) = S(u, v) + d n(u, v)` at the same parameters, `n`
//! the base's NURB normal `S_u x S_v / |S_u x S_v|` (Elber & Cohen 1991; the certificate
//! is the sheet's own). The net keeps `S`, `d` and `bound` as its definition
//! (`docs/definitions-and-certificates.md` §4.1): [`crate::surface::surface::p2::Surface::certified_bound`]
//! answers the bound, and [`OffsetDefinition::evaluate_definition`] the definition's point
//! at the net's parameters.
//!
//! **Parameters.** The base is kept as it was built and read through a map of the net's
//! parameters (an affine map per direction and a swap). Reparametrising the base itself
//! instead would flip its normal on every reversal and swap (`S_u x S_v` changes sign), so
//! `d` would have to change sign with it; the map keeps the base, its normal and `d` as
//! certified, and the net and the definition at the same parameters.
//!
//! **Evaluation.** The definition's partials are those of `O = S + d n` from the base's one
//! order higher, by Leibniz's rule on `N = S_u x S_v` and `L = |N|` (`n L = N`, `L^2 = N.N`;
//! the rational derivatives of Piegl & Tiller §4.5 with `L` for the weight), carried to the
//! net's parameters by the map.
//!
//! **Records.** A sheet's record keeps the base as stored, `d`, the bound and the map
//! ([`OffsetDefinition::to_record`]); read back, the net is certified against the definition
//! again before the face is an operand ([`OffsetDefinition::recertify`]), and a net not
//! within the bound refuses the face (`docs/definitions-and-certificates.md` §7 invariant 8).
//! The net is certified over its own domain, mapped to the base's parameters, and only where
//! each of its patches lies within one patch of the base; any other net is refused, never
//! certified by a guess.
//!
//! **Motions.** The definition follows a rigid motion and a uniform positive scale `f` of its
//! net: the base moves with it, `d` and the bound scale by `f`, and the bound takes in how
//! far the placement is from a rotation and the rounding of moving the base (the net's own
//! rounding is added by the surface that moves it, as a sweep's). A scale that is not
//! uniform leaves no offset of the moved base, and the net moves without its definition.
//! A placement is proper (its Z is `X x Y`), so a motion keeps the normal's sense.
//!
//! Deviations: no recursion; the base's own nesting is bounded by the surface's geometry
//! nesting check.

use crate::blend::fillet_section::interval::{round_up, Ivl};
use crate::blend::fillet_section::recertify::transform_rounding;
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::math::MAX_DERIVATIVE;
use crate::nurbs::srf_basic::Surface as Nurb;
use crate::nurbs::srf_tool::p1::PATCH_SNAP_TOL;
use crate::offset::construction::sheets::{offset_net_bound, offset_net_bound_unrounded, AxisMap};
use crate::surface::procedural_blend::convert::{surface_of, surface_record};
use crate::surface::procedural_blend::record::{OffsetDefinitionRecord, ParameterMapRecord};
use crate::surface::procedural_blend::{Proof, UNCERTIFIED_CEILING};
use crate::surface::surface::p2::{Surface, SurfaceKind};

const OP: &str = "surface::offset_definition";
/// How the net's parameters reach the base's: the base's parameter `i` is
/// `a[i] + b[i] t`, `t` the net's u for `i = 0` and its v for `i = 1`, or the other way
/// round where `swapped`.
#[derive(Debug, Clone, PartialEq)]
struct OffsetMap {
    a: [f64; 2],
    b: [f64; 2],
    swapped: bool,
}

impl Default for OffsetMap {
    fn default() -> Self {
        Self {
            a: [0.0, 0.0],
            b: [1.0, 1.0],
            swapped: false,
        }
    }
}

impl OffsetMap {
    /// The base's parameters at the net's `uv`.
    fn base_uv(&self, uv: Point2) -> Point2 {
        let (s, t) = if self.swapped {
            (uv.y, uv.x)
        } else {
            (uv.x, uv.y)
        };
        let [a0, a1] = self.a;
        let [b0, b1] = self.b;
        Point2::new(a0 + b0 * s, a1 + b1 * t)
    }

    /// The net's parameters at the base's `uv`: [`OffsetMap::base_uv`] the other way round.
    fn net_uv(&self, uv: Point2) -> Point2 {
        let [a0, a1] = self.a;
        let [b0, b1] = self.b;
        let (s, t) = ((uv.x - a0) / b0, (uv.y - a1) / b1);
        if self.swapped {
            Point2::new(t, s)
        } else {
            Point2::new(s, t)
        }
    }

    /// The net `g` turned, exactly, so that its parameters reach the base's rising, and the
    /// map that then takes them there: its rows and columns exchanged where the map swaps,
    /// and a direction the map reverses (`b < 0`) reversed by negating its knots (`t -> -t`,
    /// exact) with its control points, so `a + b t = a + (-b)(-t)`. No knot is mapped here:
    /// the certificate maps the net's breakpoints and bounds the rounding of doing so
    /// ([`offset_net_bound`]).
    ///
    /// # Errors
    ///
    /// Those of making the surface.
    fn oriented(&self, g: &Nurb) -> Result<(Nurb, [AxisMap; 2])> {
        let (p, q) = g.degrees();
        let mut rows = g.cpts();
        let (mut ku, mut kv, mut du, mut dv) = (g.u_knots().to_vec(), g.v_knots().to_vec(), p, q);
        if self.swapped {
            let width = rows.first().map_or(0, Vec::len);
            rows = (0..width)
                .map(|j| rows.iter().filter_map(|r| r.get(j).copied()).collect())
                .collect();
            core::mem::swap(&mut ku, &mut kv);
            core::mem::swap(&mut du, &mut dv);
        }
        let negated = |k: Vec<f64>| k.into_iter().rev().map(|t| -t).collect::<Vec<f64>>();
        let [a0, a1] = self.a;
        let [b0, b1] = self.b;
        if b0 < 0.0 {
            rows.reverse();
            ku = negated(ku);
        }
        if b1 < 0.0 {
            for row in &mut rows {
                row.reverse();
            }
            kv = negated(kv);
        }
        Ok((
            Nurb::new(rows, du, dv, ku, kv)?,
            [(a0, b0.abs()), (a1, b1.abs())],
        ))
    }
}

/// How far `rotate_n_move` is from a rotation and a translation: `eps = 3 eta`, `eta` the
/// largest of `| |X|^2 - 1 |`, `| |Y|^2 - 1 |`, `|X . Y|`, enclosed with the rounding of
/// computing it, so the motion is `R + E` with `R` a rotation and `|E| <= eps`
/// ([`OffsetDefinition::transform`]).
///
/// # Errors
///
/// `InvalidInput` for a placement too far from a rotation (`eps >= 1`, NaN included).
fn motion_deviation(rotate_n_move: &Axis2Placement) -> Result<f64> {
    let (x, y) = (rotate_n_move.x_axis(), rotate_n_move.y_axis());
    // eta enclosed with its rounding (rounded intervals), so eps holds the exact one
    let ivl = |v: Vec3| [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)];
    let dot = |[a0, a1, a2]: [Ivl; 3], [b0, b1, b2]: [Ivl; 3]| a0 * b0 + a1 * b1 + a2 * b2;
    let (xi, yi, one) = (ivl(x), ivl(y), Ivl::from(1.0));
    let eta = (dot(xi, xi) - one)
        .mag()
        .max((dot(yi, yi) - one).mag())
        .max(dot(xi, yi).mag());
    let eps = round_up(3.0 * eta);
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(eps < 1.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the placement is a rotation and a translation",
        ));
    }
    Ok(eps)
}

/// How far the linear part `A` of the mirror about `mirror_plane`'s XY plane, as computed
/// ([`Axis2Placement::mirror_matrix`]), is from a reflection: `eps = 3 max |A^T A - 1|`, the
/// entries enclosed with the rounding of computing them. A singular value `s` of `A` has
/// `|s - 1| <= |s^2 - 1|`, at most the norm of `A^T A - 1`, itself at most three times its
/// largest entry; so `A` is within `eps` of the orthogonal factor of its polar decomposition.
///
/// # Errors
///
/// `InvalidInput` for a placement too far from a frame of unit axes (`eps >= 1`, NaN included).
fn mirror_deviation(mirror_plane: &Axis2Placement) -> Result<f64> {
    let [[xx, xy, xz, _], [yx, yy, yz, _], [zx, zy, zz, _], _] = mirror_plane.mirror_matrix();
    let columns = [[xx, yx, zx], [xy, yy, zy], [xz, yz, zz]].map(|c| c.map(Ivl::from));
    let dot = |[a0, a1, a2]: [Ivl; 3], [b0, b1, b2]: [Ivl; 3]| a0 * b0 + a1 * b1 + a2 * b2;
    let [a, b, c] = columns;
    let one = Ivl::from(1.0);
    let most = [
        dot(a, a) - one,
        dot(b, b) - one,
        dot(c, c) - one,
        dot(a, b),
        dot(b, c),
        dot(c, a),
    ]
    .iter()
    .fold(
        0.0_f64,
        |most, e| if e.mag() <= most { most } else { e.mag() },
    );
    let eps = round_up(3.0 * most);
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(eps < 1.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the mirror plane is a frame of unit axes",
        ));
    }
    Ok(eps)
}

/// How far `scale` is from the uniform scale `f`, its x: the largest `|s / f - 1|`, rounded up.
/// The motion of a rotation read off a matrix scales by its rows' lengths, which are 1 to
/// rounding only.
fn scale_spread(scale: Option<Vec3>) -> f64 {
    scale.map_or(0.0, |s| {
        let off = |c: f64| (Ivl::from(c) / Ivl::from(s.x) - Ivl::from(1.0)).mag();
        off(s.y).max(off(s.z))
    })
}

/// The bound of a net within `bound` of an offset by `distance` after both move by
/// `rotate_n_move` after the scale `scale`, uniform to rounding ([`OffsetDefinition::transform`]):
/// `f (1 + eps) bound + f |d| 3 eps / (1 - eps) + rounding`, rounded up, `f` the scale's x and
/// `eps` the motion's distance from `f` times a rotation: the placement's `e`
/// ([`motion_deviation`]) with the scale's `s` ([`scale_spread`]), `(R + E) (1 + D)` being within
/// `e + s (1 + e)` of `R` (the image of the normal is
/// within `eps` of the rotated one, the moved base's unit normal within `2 eps / (1 - eps)`
/// of it) and `rounding` that of moving what was moved
/// ([`crate::blend::fillet_section::recertify::transform_rounding`]).
///
/// # Errors
///
/// Those of [`motion_deviation`]; `InvalidInput` for a bound that is not finite.
pub(crate) fn moved_offset_bound(
    rotate_n_move: &Axis2Placement,
    scale: Option<Vec3>,
    bound: f64,
    distance: f64,
    rounding: f64,
) -> Result<f64> {
    let (e, s) = (motion_deviation(rotate_n_move)?, scale_spread(scale));
    isometry_bound(
        round_up(e + s * (1.0 + e)),
        scale.map_or(1.0, |s| s.x),
        bound,
        distance,
        rounding,
    )
}

/// [`moved_offset_bound`] for a motion `f (R + E) + t`, `R` an isometry (a rotation or a
/// reflection) and `|E| <= eps`.
///
/// # Errors
///
/// `InvalidInput` for a bound that is not finite.
fn isometry_bound(eps: f64, f: f64, bound: f64, distance: f64, rounding: f64) -> Result<f64> {
    let bound =
        round_up(f * bound * (1.0 + eps) + f * distance.abs() * 3.0 * eps / (1.0 - eps) + rounding);
    if !bound.is_finite() {
        return Err(SolidError::invalid_input(OP, "the moved bound is finite"));
    }
    Ok(bound)
}

/// An offset sheet's definition: the base `S`, the distance `d` along its NURB normal, and
/// the certified bound of the net from `S + d n` (module docs).
#[derive(Debug, Clone)]
pub struct OffsetDefinition {
    /// The surface the offset is of (the sub-net the sheet was certified on).
    pub(crate) base: Surface,
    /// The signed distance along the base's NURB normal.
    distance: f64,
    /// The certified bound of the net from the definition at the same parameters.
    bound: f64,
    /// How the net's parameters reach the base's.
    map: OffsetMap,
    /// Not in the record: the net was built with "Certify geometry" off, and `bound` is its
    /// sampled estimate, not proved ([`OffsetDefinition::prove_in_place`] proves it).
    uncertified: bool,
}

/// Not upstream (check-once): the content digest ([`crate::geom::content`]) of everything an
/// offset sheet's definition evaluates and states: its base, distance, bound and parameter map,
/// and whether the bound was proved. So the faces of a shell are tested once by the body check,
/// and a later feature that leaves them as they were finds them clean.
impl crate::geom::content::Content for OffsetDefinition {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            base,
            distance,
            bound,
            map: OffsetMap { a, b, swapped },
            uncertified,
        } = self;
        d.tag(0x0FFD);
        base.content(d)?;
        d.f64(*distance);
        d.f64(*bound);
        d.f64s(a);
        d.f64s(b);
        d.bool(*swapped);
        d.bool(*uncertified);
        Some(())
    }
}

impl OffsetDefinition {
    /// The offset of `base` by `distance`, its net certified within `bound`, at the base's
    /// own parameters.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a distance not finite or a bound not finite and non-negative.
    pub fn new(base: Surface, distance: f64, bound: f64) -> Result<Self> {
        if !distance.is_finite() {
            return Err(SolidError::invalid_input(OP, "the distance is finite"));
        }
        if !(bound.is_finite() && bound >= 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "the bound is finite and non-negative",
            ));
        }
        Ok(Self {
            base,
            distance,
            bound,
            map: OffsetMap::default(),
            uncertified: false,
        })
    }

    /// Whether the net was built with "Certify geometry" off: its bound is a sampled
    /// estimate, not proved ([`OffsetDefinition::prove_in_place`] proves it).
    #[must_use]
    pub const fn is_uncertified(&self) -> bool {
        self.uncertified
    }

    /// Proves the net `net` of a definition built with "Certify geometry" off
    /// ([`OffsetDefinition::recertify`], whatever the kernel's setting): within its stated
    /// bound ([`Proof::Proved`]), the mark then cleared; failing that within
    /// [`UNCERTIFIED_CEILING`] times it, the bound then the one proved and the mark cleared
    /// ([`Proof::Rebounded`]); or neither ([`Proof::NotProved`]: bound and mark kept), as a
    /// blend built with it off is proved. Nothing is refused: the caller decides.
    ///
    /// # Errors
    ///
    /// A cancel and an empty fuel tank; every other failure of the proof is
    /// [`Proof::NotProved`].
    pub fn prove_in_place(&mut self, k: &Kernel, net: &BSplineSurface) -> Result<Proof> {
        let proved = match self.recertify(k, net) {
            Ok(b) => b,
            Err(e) if e.is_cancelled() || e.is_out_of_fuel() => return Err(e),
            Err(_) => return Ok(Proof::NotProved),
        };
        if proved <= self.bound {
            self.uncertified = false;
            return Ok(Proof::Proved(proved));
        }
        if proved <= UNCERTIFIED_CEILING * self.bound
            || self.take_proof_of_old_bound(k, net, proved)?
        {
            self.bound = proved;
            self.uncertified = false;
            return Ok(Proof::Rebounded(proved));
        }
        Ok(Proof::NotProved)
    }

    /// The base.
    #[must_use]
    pub const fn base(&self) -> &Surface {
        &self.base
    }

    /// The signed distance along the base's NURB normal.
    #[must_use]
    pub const fn distance(&self) -> f64 {
        self.distance
    }

    /// The net's certified distance from the definition.
    #[must_use]
    pub const fn bound(&self) -> f64 {
        self.bound
    }

    /// The definition's point at the net's `uv`: `S + d n` at the base's parameters the map
    /// gives ([`OffsetDefinition::evaluate_definition_partials`]).
    ///
    /// # Errors
    ///
    /// Those of [`OffsetDefinition::evaluate_definition_partials`].
    pub fn evaluate_definition(&self, k: &Kernel, uv: Point2) -> Result<Point3> {
        self.evaluate_definition_partials(k, uv, 0, 0)?
            .first()
            .and_then(|row| row.first())
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "the definition gave no point"))
    }

    /// The definition's point and partials at the net's `uv`, `D[i][j]` taken `i` times in
    /// the net's u and `j` times in its v, `i <= highest_u_deriv`, `j <= highest_v_deriv`
    /// (each at most [`MAX_PARTIAL_ORDER`]): those of `O = S + d n` at the base's
    /// parameters ([`offset_partials`], from the base's partials one order higher), carried
    /// to the net's by the map (an affine map per direction scales the `i`-th partial by
    /// `b^i`; a swap exchanges the orders).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an order past [`MAX_PARTIAL_ORDER`]; `Degenerate` where the base's
    /// normal vanishes; those of the base's evaluation.
    pub fn evaluate_definition_partials(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
    ) -> Result<Vec<Vec<Vec3>>> {
        self.partials_on(
            k,
            uv,
            highest_u_deriv,
            highest_v_deriv,
            EvaluateFlags::default(),
        )
    }

    fn partials_on(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        base_flags: EvaluateFlags,
    ) -> Result<Vec<Vec<Vec3>>> {
        if highest_u_deriv > MAX_PARTIAL_ORDER || highest_v_deriv > MAX_PARTIAL_ORDER {
            return Err(SolidError::invalid_input(
                OP,
                "an offset's definition gives partials to order three",
            ));
        }
        let swapped = self.map.swapped;
        let (pu, pv) = if swapped {
            (highest_v_deriv, highest_u_deriv)
        } else {
            (highest_u_deriv, highest_v_deriv)
        };
        // (a rational base's partials do not vanish past its degrees: every order is the
        // base's own, rational, evaluation)
        let base = self
            .base
            .evaluate(k, self.map.base_uv(uv), pu + 1, pv + 1, base_flags)?;
        let o = offset_partials(&base, self.distance, (pu, pv))?;
        let [b0, b1] = self.map.b;
        let power = |x: f64, n: usize| (0..n).fold(1.0, |acc, _| acc * x);
        (0..=highest_u_deriv)
            .map(|i| {
                (0..=highest_v_deriv)
                    .map(|j| {
                        let (p, q) = if swapped { (j, i) } else { (i, j) };
                        o.get(p * (pv + 1) + q)
                            .map(|x| *x * (power(b0, p) * power(b1, q)))
                            .ok_or_else(|| SolidError::invalid_input(OP, "a missing partial"))
                    })
                    .collect()
            })
            .collect()
    }

    /// Whether the definition follows a motion of its net by `scale`: under a rigid motion
    /// and a uniform positive scale only. Uniform within [`crate::math::EFF_ZERO`], not exactly:
    /// `transform_matrix` passes a rotation's rows' lengths as the scale, and they are 1 to
    /// rounding only. The bound takes in what they differ by ([`moved_offset_bound`]).
    #[must_use]
    pub fn follows(scale: Option<Vec3>) -> bool {
        scale.is_none_or(|s| {
            s.x > 0.0 && s.x.is_finite() && scale_spread(scale) <= crate::math::EFF_ZERO
        })
    }

    /// Moves the definition with its net by `rotate_n_move` after the scale `scale` (one it
    /// [`OffsetDefinition::follows`]). With `f` the scale and `eps = 3 eta` (`eta` the
    /// largest of `| |X|^2 - 1 |`, `| |Y|^2 - 1 |`, `|X . Y|`, enclosed with the rounding of
    /// computing it), the motion is `f (R + E) + t`,
    /// `R` a rotation and `|E| <= eps`; the moved net is then within
    /// `f (1 + eps) bound + f |d| 3 eps / (1 - eps)` of the moved base's offset by `f d`
    /// (the image of `n` is within `eps` of `R n`, the moved base's unit normal within
    /// `2 eps / (1 - eps)` of it), to which the rounding of moving a B-spline base adds
    /// its own ([`transform_rounding`]).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a scale it does not follow or a placement too far from a rotation
    /// (`eps >= 1`); those of the base's motion.
    pub(crate) fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        depth: usize,
    ) -> Result<()> {
        if !Self::follows(scale) {
            return Err(SolidError::invalid_input(
                OP,
                "an offset's definition moves rigidly or by a uniform scale",
            ));
        }
        let f = scale.map_or(1.0, |s| s.x);
        // (a placement too far from a rotation refuses before the base moves)
        motion_deviation(rotate_n_move)?;
        let mut base = self.base.clone();
        base.transform_at_depth(k, rotate_n_move, scale, depth + 1)?;
        let rounding = match base.kind() {
            SurfaceKind::BSpline(net) => transform_rounding(net)?,
            _ => 0.0,
        };
        let bound = moved_offset_bound(rotate_n_move, scale, self.bound, self.distance, rounding)?;
        self.base = base;
        self.distance *= f;
        self.bound = bound;
        Ok(())
    }

    /// The definition of the net's mirror image `mirrored` about `mirror_plane`'s XY plane
    /// ([`Surface::create_mirror_surface`], which keeps the parameters): the mirrored base,
    /// offset by `-d`. A reflection `R` takes `S + d n` to `R S + d R n`, and the mirrored
    /// base's own normal is `-R n`: a reflection turns the cross product of its partials over.
    /// The bound takes in how far the mirror is from a reflection ([`mirror_deviation`]) and the
    /// rounding of mirroring the base and the net, as a motion's does
    /// ([`OffsetDefinition::transform`]).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a plane whose axes are no unit frame; those of the base's mirror and
    /// of reading the nets.
    pub(crate) fn mirrored(
        &self,
        k: &Kernel,
        mirror_plane: &Axis2Placement,
        mirrored: &BSplineSurface,
    ) -> Result<Self> {
        let base = self.base.create_mirror_surface(k, mirror_plane)?;
        let mut rounding = transform_rounding(mirrored)?;
        if let SurfaceKind::BSpline(net) = base.kind() {
            rounding += transform_rounding(net)?;
        }
        let bound = isometry_bound(
            mirror_deviation(mirror_plane)?,
            1.0,
            self.bound,
            self.distance,
            rounding,
        )?;
        Ok(Self {
            base,
            distance: -self.distance,
            bound,
            map: self.map.clone(),
            uncertified: self.uncertified,
        })
    }

    /// Adds the rounding of moving the net `net` (already moved) to the bound, as a moved
    /// sweep's ([`crate::surface::procedural_sweep::ProceduralSweep::add_motion_rounding`]).
    ///
    /// # Errors
    ///
    /// Those of reading the net.
    pub(crate) fn add_motion_rounding(&mut self, net: &BSplineSurface) -> Result<()> {
        self.bound = round_up(self.bound + transform_rounding(net)?);
        Ok(())
    }

    /// The definition as its record: the base's NURBS form as stored, the distance, the bound
    /// and the map.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a base without a NURBS form; those of making it and of reading it.
    pub fn to_record(&self, k: &Kernel) -> Result<OffsetDefinitionRecord> {
        let base = as_b_spline(k, &self.base)?
            .ok_or_else(|| SolidError::invalid_input(OP, "an offset's base has a NURBS form"))?;
        Ok(OffsetDefinitionRecord {
            base: surface_record(&base)?,
            distance: self.distance,
            bound: self.bound,
            map: ParameterMapRecord {
                a: self.map.a,
                b: self.map.b,
                swapped: self.map.swapped,
            },
        })
    }

    /// The definition a record holds, exactly: the base as its stored numbers, the distance,
    /// the bound and the map. Not checked against a net: [`OffsetDefinition::recertify`]
    /// does that.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a record its structural check refuses
    /// ([`OffsetDefinitionRecord::validate`]) or a map that is singular; those of the base's
    /// NURBS and of [`OffsetDefinition::new`].
    pub fn from_record(_k: &Kernel, rec: &OffsetDefinitionRecord) -> Result<Self> {
        rec.validate()
            .map_err(|e| SolidError::invalid_input(OP, e.reason))?;
        if rec.distance == 0.0 {
            return Err(SolidError::invalid_input(
                OP,
                "an offset by zero is its base",
            ));
        }
        if rec.map.b.contains(&0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "an offset's map is not singular",
            ));
        }
        let base = Surface::from(surface_of(&rec.base)?);
        let mut def = Self::new(base, rec.distance, rec.bound)?;
        def.map = OffsetMap {
            a: rec.map.a,
            b: rec.map.b,
            swapped: rec.map.swapped,
        };
        Ok(def)
    }

    /// The distance the net `net` (a net as written or read back) is proved within of this
    /// definition: the bound of `net` over its own domain, whatever piece or basis of the certified
    /// net it is (a face split, knots inserted, the net moved), mapped to the base's parameters, from
    /// `S + d n` by the sheet's own certificate
    /// ([`crate::offset::construction::sheets::offset_net_bound`], Elber & Cohen on every
    /// patch). The caller compares it with the stored bound: a writer stores this value, and a
    /// reader refuses a net proved past the stored bound.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a net or base without a NURBS form; those of the certificate (a rational
    /// net, a net past the base's domain, a cancel).
    pub fn recertify(&self, k: &Kernel, net: &BSplineSurface) -> Result<f64> {
        crate::profile::profile_scope!(k, "offset::recertify");
        proved_net_bound(k, &self.base, net, &self.map, self.distance)
    }

    /// The offset of this definition by `by` more along its net's normal: the base's offset by the
    /// two distances together, at the net's parameters, as far as the base runs. A regular offset's
    /// normal is its base's at the same parameters, so the offset of `S + d n` by `by` is
    /// `S + (d + by) n`. Nothing is taken from the net: its patches meet at small angles, and an
    /// offset of it opens along their joints by the angle times `by`, where the offset of `S`
    /// runs on.
    ///
    /// The base can run on past the net's `domain` ([`OffsetDefinition::on_base`]), and the offset
    /// runs on with it: a face moved so that it grows takes the surface it was made from, and only
    /// past that surface's own end an extension of it. Two faces that are tangent along an edge,
    /// each cut at its own height, so stay tangent where they grow.
    ///
    /// Where the two distances cancel, the offset is the base itself. `None` where the base's own
    /// offset collapses.
    ///
    /// # Errors
    ///
    /// Those of [`OffsetDefinition::base_at_net`] and of [`Surface::create_offset_surface`].
    pub(crate) fn offset_by(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        by: f64,
        approx_tol_3d: f64,
    ) -> Result<Option<Surface>> {
        let (base, distance) = self.base_at_net(k, domain, true)?;
        let total = distance + by;
        if total == 0.0 {
            return Ok(Some(base));
        }
        base.create_offset_surface(k, total, approx_tol_3d)
    }

    /// Whether the offset of [`OffsetDefinition::offset_by`] collapses
    /// ([`Surface::offset_collapses`] of the base by the two distances together).
    ///
    /// # Errors
    ///
    /// Those of [`OffsetDefinition::base_at_net`] and of [`Surface::offset_collapses`].
    pub(crate) fn offset_by_collapses(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        by: f64,
        tol: f64,
    ) -> Result<bool> {
        let (base, distance) = self.base_at_net(k, domain, false)?;
        base.offset_collapses(k, distance + by, tol)
    }

    /// The base over what the net's `domain` covers of it, or the `whole` of it, turned to the
    /// net's parameters by the
    /// map, and the definition's distance along the normal it then has: a swap and each reversal
    /// turn the normal over, so the distance changes sign with each.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a base without a NURBS form; those of cutting and turning it.
    pub fn base_at_net(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        whole: bool,
    ) -> Result<(Surface, f64)> {
        let no_form = || SolidError::invalid_input(OP, "an offset's base has a NURBS form");
        let mut base = if matches!(self.base.kind(), SurfaceKind::BSpline(_)) {
            // (bit for bit: a plain copy takes knots close to each other together)
            self.base.clone_exact_bounded()
        } else {
            Surface::from(
                as_b_spline(k, &self.base)?
                    .ok_or_else(no_form)?
                    .into_owned(),
            )
        };
        let (min, max) = (
            self.map.base_uv(domain.min()),
            self.map.base_uv(domain.max()),
        );
        let all = base.natural_uv_domain_with_nurb(k)?;
        // the net's parameters over the base that is kept
        let mut domain = *domain;
        if whole {
            let (a, b) = (self.map.net_uv(all.min()), self.map.net_uv(all.max()));
            domain = Extent2d::from_bounds(
                domain.min().x.min(a.x).min(b.x),
                domain.min().y.min(a.y).min(b.y),
                domain.max().x.max(a.x).max(b.x),
                domain.max().y.max(a.y).max(b.y),
            );
        }
        // (the net lies within the base's domain; the bounds take off the rounding of the map)
        let mut covered = Extent2d::from_bounds(
            min.x.min(max.x).max(all.min().x),
            min.y.min(max.y).max(all.min().y),
            min.x.max(max.x).min(all.max().x),
            min.y.max(max.y).min(all.max().y),
        );
        if !whole && covered != all {
            base.trim_with_domain(k, &mut covered)?;
        }
        if self.map == OffsetMap::default() {
            return Ok((base, self.distance));
        }
        let mut distance = self.distance;
        let [b0, b1] = self.map.b;
        for (reversed, param) in [(b0 < 0.0, SurfParamType::U), (b1 < 0.0, SurfParamType::V)] {
            if reversed {
                base.reverse(k, param)?;
                distance = -distance;
            }
        }
        if self.map.swapped {
            base.swap_uv(k)?;
            distance = -distance;
        }
        base.reparameterize(k, &domain)?;
        Ok((base, distance))
    }

    /// This definition on `base`, the surface its own base was cut from, at the same parameters
    /// ([`with_knots_of_cut`]). The net's bound is what `net` proves on it, or the bound as stated
    /// where nothing was proved ([`OffsetDefinition::is_uncertified`]). `None` where the
    /// definition's base is not a B-spline surface at its net's parameters, `base` is not one
    /// either, does not run on past it, or the net is not proved as near its offset: the definition
    /// then stays on the base it has.
    ///
    /// # Errors
    ///
    /// A cancel and an empty fuel tank; those of the domains.
    fn on_base(&self, k: &Kernel, base: &Surface, net: &BSplineSurface) -> Result<Option<Self>> {
        let (SurfaceKind::BSpline(own), SurfaceKind::BSpline(whole)) =
            (self.base.kind(), base.kind())
        else {
            return Ok(None);
        };
        if self.map != OffsetMap::default() {
            return Ok(None);
        }
        let Some(whole) = with_knots_of_cut(whole, own) else {
            return Ok(None);
        };
        let base = Surface::from(whole);
        let (cut, all) = (
            self.base.natural_uv_domain_with_nurb(k)?,
            base.natural_uv_domain_with_nurb(k)?,
        );
        let holds = all.min().x <= cut.min().x
            && all.min().y <= cut.min().y
            && all.max().x >= cut.max().x
            && all.max().y >= cut.max().y;
        if !holds || all == cut {
            return Ok(None);
        }
        let mut definition = self.clone();
        if !self.uncertified {
            definition.bound = match sheet_bound(k, &base, net, self.distance) {
                // (the same surface over the net, but for the cut's rounding: a bound that grew to
                // more than twice what it was says that `base` is another one)
                Ok(bound) if bound <= 2.0 * self.bound => bound,
                Err(e) if e.is_cancelled() || e.is_out_of_fuel() => return Err(e),
                _ => return Ok(None),
            };
        }
        definition.base = base;
        Ok(Some(definition))
    }

    /// Whether the stated bound, which the net's proof `proved` ([`OffsetDefinition::recertify`])
    /// passes, is one a record made before #28777 states for these very numbers
    /// ([`offset_net_bound_unrounded`]: the same certificate, its rounding left out). The net is
    /// then the one the definition was written with, and `proved`, the bound with its rounding
    /// in, is taken for it. `false`, the bound kept, for any other net, and where nothing finite
    /// is proved.
    ///
    /// # Errors
    ///
    /// A cancel and an empty fuel tank; every other failure is `false`.
    pub(crate) fn take_proof_of_old_bound(
        &mut self,
        k: &Kernel,
        net: &BSplineSurface,
        proved: f64,
    ) -> Result<bool> {
        if !proved.is_finite() {
            return Ok(false);
        }
        let stated = net_bound_with(
            k,
            &self.base,
            net,
            &self.map,
            self.distance,
            offset_net_bound_unrounded,
        );
        match stated {
            Ok(stated) if stated <= self.bound => {
                self.bound = proved;
                Ok(true)
            }
            Err(e) if e.is_cancelled() || e.is_out_of_fuel() => Err(e),
            _ => Ok(false),
        }
    }

    /// A solver support for a closed chamfer on an offset of an extrusion. Interpolation
    /// controls the offset net's position, but the two normals at its seam can differ:
    /// rolling another offset along them then gives two positions for one rail vertex.
    /// The exact offset of the extrusion translates its section by the same sweep vector.
    /// Interpolate that section with its own one-sided derivatives at every knot and use
    /// the replacement only if the original offset certificate also covers it.
    pub fn closed_chamfer_support(
        &self,
        k: &Kernel,
        surface: &Surface,
        setback: f64,
        tolerance: f64,
    ) -> Result<Option<Surface>> {
        use crate::nurbs::b_spline_surface::p1::SurfParamType;
        use crate::nurbs::knots::Side;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::surface::surf_of_extrusion::SurfOfExtrusion;

        let (SurfaceKind::BSpline(base), SurfaceKind::BSpline(sheet)) =
            (self.base.kind(), surface.kind())
        else {
            return Ok(None);
        };
        let base_u = base.degree(SurfParamType::V) == 1;
        let along_u = base_u != self.map.swapped;
        let uv = |s, t| {
            if along_u {
                Point2::new(s, t)
            } else {
                Point2::new(t, s)
            }
        };
        let Some(net) = sheet.gw_nurb() else {
            return Ok(None);
        };
        let mut breaks = if along_u {
            net.u_knots()
        } else {
            net.v_knots()
        }
        .to_vec();
        breaks.dedup();
        let ([s0, s1], [t0, t1]) = {
            let dom = sheet.natural_uv_domain();
            let u = [dom.min().x, dom.max().x];
            let v = [dom.min().y, dom.max().y];
            if along_u {
                (u, v)
            } else {
                (v, u)
            }
        };
        let mid = 0.5 * (t0 + t1);
        let normal = |s| {
            surface
                .evaluate_normal(k, uv(s, mid), Side::Left, Side::Left)?
                .unitize()
        };
        let jet = |s, after: bool| -> Result<(Point3, Vec3)> {
            // Evaluate on the piece inside this span, including under a reversed map.
            let [u_scale, v_scale] = self.map.b;
            let forwards = (if base_u { u_scale } else { v_scale }) > 0.0;
            let side = if after == forwards {
                Side::Left
            } else {
                Side::Right
            };
            let mut flags = EvaluateFlags::default();
            if base_u {
                flags.u_side = side;
            } else {
                flags.v_side = side;
            }
            let (du, dv) = (usize::from(along_u), usize::from(!along_u));
            let derivatives = self.partials_on(k, uv(s, t0), du, dv, flags)?;
            let entry = |i: usize, j: usize| {
                derivatives
                    .get(i)
                    .and_then(|r| r.get(j))
                    .copied()
                    .ok_or_else(|| {
                        SolidError::invalid_input(OP, "the offset section gave no derivative")
                    })
            };
            Ok((entry(0, 0)?, entry(du, dv)?))
        };
        // Only select a replacement when the exact extrusion has a smooth closed
        // seam and the fitted wall's different end normals would split its rail.
        let select_seam = || -> Result<Option<Point3>> {
            if SurfOfExtrusion::is_nurb_surface_surf_of_extrusion(k, base, 1.0)?.is_none() {
                return Ok(None);
            }
            // The section builder identifies its first and last station at its solve
            // precision (GnSectionFsg::build), even within the body's zone.
            let station_tol = 1.0e-9 * surface.evaluate_point(k, uv(s0, mid))?.length().max(1.0);
            if normal(s0)?.distance(normal(s1)?) * setback.abs() <= tolerance.min(station_tol) {
                return Ok(None);
            }
            let (first, tangent) = jet(s0, true)?;
            let (last, end_tangent) = jet(s1, false)?;
            // A crease has two true rail ends.
            let closed = first.distance(last) <= 128.0 * f64::EPSILON * (1.0 + first.length())
                && tangent.unitize()?.distance(end_tangent.unitize()?) <= 128.0 * f64::EPSILON;
            Ok(closed.then_some(first))
        };
        let Some(first) = crate::error::ignored(select_seam())?.flatten() else {
            return Ok(None);
        };
        let sweep = self.evaluate_definition(k, uv(s0, t1))? - first;
        let row = |p: Vec3| {
            (0..4)
                .map(|j| {
                    let q = p + sweep * (f64::from(j) / 3.0);
                    CPoint::new(q.x, q.y, q.z, NOW)
                })
                .collect::<Vec<_>>()
        };
        // The sheet certificate already bounded this subdivision. A finer Hermite
        // interpolant may be needed to meet that same bound.
        let initial_stations = breaks.len();
        let not_certified = |stations: usize| {
            SolidError::blend(
                OP,
                crate::error::blend::BlendFailure::NotCertified {
                    halvings: stations.saturating_sub(initial_stations),
                    stations,
                },
            )
        };
        // a sheet built with "Certify geometry" off states a sampled bound: the replacement is
        // held to what the sheet itself proves, as a certified sheet's stated bound is that proof
        let limit = if self.uncertified {
            self.bound.max(self.recertify(k, sheet)?)
        } else {
            self.bound
        };
        let max_spans = crate::offset::construction::sheets::MAX_SPANS;
        while breaks.len() <= max_spans + 1 {
            let mut rows = vec![row(first)];
            let mut knots = vec![s0; 4];
            for pair in breaks.windows(2) {
                k.check_cancelled(OP)?;
                let &[a, b] = pair else { continue };
                let (pa, da) = jet(a, true)?;
                let (pb, db) = jet(b, false)?;
                let h = (b - a) / 3.0;
                rows.extend([row(pa + da * h), row(pb - db * h), row(pb)]);
                knots.extend([b; 3]);
            }
            knots.push(s1);
            let mut g = Nurb::new(rows, 3, 3, knots, vec![t0, t0, t0, t0, t1, t1, t1, t1])?;
            if !along_u {
                g.swap_uv();
            }
            let candidate = BSplineSurface::from_nurb(g, false);
            if self.recertify(k, &candidate)? <= limit {
                let mut support = Surface::from(candidate);
                support.set_offset_definition(self.clone());
                return Ok(Some(support));
            }
            if breaks.len() > max_spans / 2 + 1 {
                break;
            }
            let mut finer = vec![s0];
            for pair in breaks.windows(2) {
                if let &[a, b] = pair {
                    let middle = 0.5 * (a + b);
                    if !(middle > a && middle < b) {
                        return Err(not_certified(breaks.len()));
                    }
                    finer.extend([middle, b]);
                }
            }
            breaks = finer;
        }
        Err(not_certified(breaks.len()))
    }

    /// The net's parameter in `u` (or v) became `w'` with `w = alpha + beta w'` (a reversal
    /// or reparametrisation of the net): the map follows.
    pub(crate) fn reparametrize_map(&mut self, u: bool, alpha: f64, beta: f64) {
        // the net's u reaches the base's first parameter unless swapped
        let idx = usize::from(u == self.map.swapped);
        if let (Some(a), Some(&b)) = (self.map.a.get_mut(idx), self.map.b.get(idx)) {
            *a += b * alpha;
        }
        if let Some(b) = self.map.b.get_mut(idx) {
            *b *= beta;
        }
    }

    /// The net's u and v swapped: the map follows.
    pub(crate) fn swap_map(&mut self) {
        self.map.swapped = !self.map.swapped;
    }
}

/// The distance `net` is within of the offset by `d` of `base`, under `map`: proved from the
/// stored numbers alone ([`offset_net_bound`]). The writer stores this value and the reader proves
/// it again from the same numbers, so the two are equal.
///
/// # Errors
///
/// `InvalidInput` for a base or a net without a NURBS form, and those of the certificate.
fn proved_net_bound(
    k: &Kernel,
    base: &Surface,
    net: &BSplineSurface,
    map: &OffsetMap,
    d: f64,
) -> Result<f64> {
    net_bound_with(k, base, net, map, d, offset_net_bound)
}

/// A certificate's bound of a net from the offset of a base, under a map.
type NetBound = fn(&Kernel, &Nurb, &Nurb, [AxisMap; 2], f64) -> Result<f64>;

/// [`proved_net_bound`] by the certificate `bound`.
fn net_bound_with(
    k: &Kernel,
    base: &Surface,
    net: &BSplineSurface,
    map: &OffsetMap,
    d: f64,
    bound: NetBound,
) -> Result<f64> {
    let no_form = || SolidError::invalid_input(OP, "a net without a NURBS form");
    let base = as_b_spline(k, base)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an offset's base has a NURBS form"))?;
    let s = base.gw_nurb().ok_or_else(no_form)?;
    let (g, oriented) = map.oriented(net.gw_nurb().ok_or_else(no_form)?)?;
    bound(k, s, &g, oriented, d)
}

/// The bound a fresh certified sheet is stored with: the distance its net `net` proves from the
/// offset of `base` by `d`, at the base's own parameters (the identity map).
///
/// # Errors
///
/// Those of [`proved_net_bound`].
pub fn sheet_bound(k: &Kernel, base: &Surface, net: &BSplineSurface, d: f64) -> Result<f64> {
    proved_net_bound(k, base, net, &OffsetMap::default(), d)
}

/// Keeps `bound` as [`sheet_bound`]'s answer for `base`, `net` and `d` in the kernel's
/// certificates, for a builder that took it on every patch of the net while building it (the
/// same value bit for bit): the sheet's record writer and reader then read it instead of proving
/// it ([`crate::geom::certificates::Proof::OffsetNet`]). Keeps nothing where a net has no NURBS
/// form.
pub fn keep_sheet_bound(k: &Kernel, base: &Surface, net: &BSplineSurface, d: f64, bound: f64) {
    let Ok(Some(base)) = as_b_spline(k, base) else {
        return;
    };
    let (Some(s), Some(g)) = (base.gw_nurb(), net.gw_nurb()) else {
        return;
    };
    if let Ok((g, map)) = OffsetMap::default().oriented(g) {
        crate::offset::construction::sheets::keep_offset_net_bound(k, s, &g, map, d, bound);
    }
}

/// The most partials in either parameter [`OffsetDefinition::evaluate_definition_partials`]
/// gives: the base's partials one order higher reach the B-spline evaluation's cap
/// ([`MAX_DERIVATIVE`]); three, the order an offset's normal derivative needs.
pub const MAX_PARTIAL_ORDER: usize = MAX_DERIVATIVE - 1;

/// `C(n, k)`, `k <= n <= MAX_PARTIAL_ORDER + 1`: exact as a double.
fn binomial(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |acc, i| {
        #[allow(clippy::cast_precision_loss)] // n and i are at most MAX_PARTIAL_ORDER + 1
        let (num, den) = ((n - i) as f64, (i + 1) as f64);
        acc * num / den
    })
}

/// The partials of `O = S + d n` at one point, `n = N / L`, `N = S_u x S_v`, `L = |N|`,
/// to orders `(pu, pv)`, flat with `[p][q]` at `p (pv + 1) + q`, from the base's partials
/// `s[i][j]` to orders `(pu + 1, pv + 1)` (a rational base's, by the rational rule of
/// Piegl & Tiller A4.4, from the base's evaluation). By Leibniz's rule in increasing (p, q):
/// `N^(p,q) = sum C(p,a) C(q,c) S^(a+1,c) x S^(p-a,q-c+1)`; `L^2 = N.N` gives
/// `2 L L^(p,q) = (N.N)^(p,q) - sum' C C L^(a,c) L^(p-a,q-c)` (`sum'` past both ends) and
/// `n L = N` gives `L n^(p,q) = N^(p,q) - sum C C L^(a,c) n^(p-a,q-c)` over `(a, c) != 0`
/// (the rational derivatives of Piegl & Tiller, *The NURBS Book* §4.5, A4.4, with `L`
/// for the weight).
///
/// # Errors
///
/// `InvalidInput` for missing partials; `Degenerate` where `N` vanishes (or is not a
/// number).
pub(crate) fn offset_partials(
    s: &[Vec<Vec3>],
    d: f64,
    (pu, pv): (usize, usize),
) -> Result<Vec<Vec3>> {
    let short = || SolidError::invalid_input(OP, "the base gave too few partials");
    let sd = |i: usize, j: usize| s.get(i).and_then(|r| r.get(j)).copied().ok_or_else(short);
    let at = |v: &[Vec3], p: usize, q: usize| v.get(p * (pv + 1) + q).copied().ok_or_else(short);
    let at1 = |v: &[f64], p: usize, q: usize| v.get(p * (pv + 1) + q).copied().ok_or_else(short);
    let mut nn: Vec<Vec3> = Vec::new();
    let mut ll: Vec<f64> = Vec::new();
    let mut un: Vec<Vec3> = Vec::new();
    let mut out: Vec<Vec3> = Vec::new();
    let mut l0 = 0.0;
    for p in 0..=pu {
        for q in 0..=pv {
            let mut n_pq = Vec3::ZERO;
            for a in 0..=p {
                for c in 0..=q {
                    let w = binomial(p, a) * binomial(q, c);
                    n_pq += sd(a + 1, c)?.cross(sd(p - a, q - c + 1)?) * w;
                }
            }
            nn.push(n_pq);
            // (N.N)^(p,q) and the sum over the lower partials of L
            let mut m = 0.0;
            let mut l_sum = 0.0;
            for a in 0..=p {
                for c in 0..=q {
                    let w = binomial(p, a) * binomial(q, c);
                    m += w * at(&nn, a, c)?.dot(at(&nn, p - a, q - c)?);
                    if (a, c) != (0, 0) && (a, c) != (p, q) {
                        l_sum += w * at1(&ll, a, c)? * at1(&ll, p - a, q - c)?;
                    }
                }
            }
            if (p, q) == (0, 0) {
                l0 = m.sqrt();
                #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
                if !(l0 > 0.0) {
                    return Err(SolidError::Degenerate {
                        operation: OP,
                        entity: None,
                    });
                }
                ll.push(l0);
            } else {
                ll.push((m - l_sum) / (2.0 * l0));
            }
            // the sum over the lower partials of n, L^(p,q) now among them
            let mut n_sum = Vec3::ZERO;
            for a in 0..=p {
                for c in 0..=q {
                    if (a, c) != (0, 0) {
                        let w = binomial(p, a) * binomial(q, c);
                        n_sum += at(&un, p - a, q - c)? * (w * at1(&ll, a, c)?);
                    }
                }
            }
            let n_unit = (n_pq - n_sum) / l0;
            un.push(n_unit);
            out.push(sd(p, q)? + n_unit * d);
        }
    }
    Ok(out)
}

/// The surface of a certified sheet: `net` (the bicubic `G` over `base`'s parameters), its
/// definition the offset of `base` by `distance` within `bound` kept
/// ([`crate::surface::surface::p2::Surface::offset_definition`]).
///
/// # Errors
///
/// Those of [`OffsetDefinition::new`].
pub fn certified_sheet_surface(
    net: Nurb,
    base: Surface,
    distance: f64,
    bound: f64,
) -> Result<Surface> {
    let definition = OffsetDefinition::new(base, distance, bound)?;
    let mut surface = Surface::from(BSplineSurface::from_nurb(net, false));
    surface.set_offset_definition(definition);
    Ok(surface)
}

/// [`certified_sheet_surface`] for a sheet built with "Certify geometry" off
/// ([`crate::offset::construction::sheets::sampled_offset`]): `bound` is its sampled
/// estimate, and the definition is marked so ([`OffsetDefinition::is_uncertified`]).
///
/// # Errors
///
/// Those of [`OffsetDefinition::new`].
pub fn sampled_sheet_surface(
    net: Nurb,
    base: Surface,
    distance: f64,
    bound: f64,
) -> Result<Surface> {
    let mut definition = OffsetDefinition::new(base, distance, bound)?;
    definition.uncertified = true;
    let mut surface = Surface::from(BSplineSurface::from_nurb(net, false));
    surface.set_offset_definition(definition);
    Ok(surface)
}

/// The surface `whole` with its knots where `cut`, a part cut from it, has them. A cut that ends
/// within [`PATCH_SNAP_TOL`] of a knot is taken at the knot and then scaled back to the end asked
/// for (`extract_patch`), which moves every knot of the part by up to that, most by rounding only;
/// a net made on the part has its patches between the part's knots, and must lie patch by patch on
/// the whole's. What this moves of the surface is in the bound the net then proves on it. `None`
/// where two of the whole's knots would fall together, or either has no net.
fn with_knots_of_cut(whole: &BSplineSurface, cut: &BSplineSurface) -> Option<BSplineSurface> {
    let mut nurb = whole.gw_nurb()?.clone();
    let part = cut.gw_nurb()?;
    let line_up = |knots: &mut [f64], of: &[f64]| -> bool {
        let before = knots.to_vec();
        for knot in knots.iter_mut() {
            let off = |c: &f64| (c - *knot).abs();
            let nearest = of.iter().copied().min_by(|a, b| off(a).total_cmp(&off(b)));
            if let Some(there) = nearest.filter(|c| off(c) <= PATCH_SNAP_TOL) {
                *knot = there;
            }
        }
        // rising knots still rise
        let pairs = |k: &[f64]| -> Vec<bool> {
            k.iter().zip(k.iter().skip(1)).map(|(a, b)| a < b).collect()
        };
        pairs(knots) == pairs(&before)
    };
    let kept =
        line_up(nurb.u_knots_mut(), part.u_knots()) && line_up(nurb.v_knots_mut(), part.v_knots());
    kept.then(|| BSplineSurface::from_nurb(nurb, false))
}

/// The offset sheet `sheet` with its definition on `whole`, the surface its base was cut from to
/// the face ([`OffsetDefinition::on_base`]). The net stays the face's own; the definition says
/// what surface the face is a part of, so a later move that makes the face grow follows that
/// surface ([`OffsetDefinition::offset_by`]). A sheet whose base is no part of a longer one, or
/// whose net is not proved on it, stays as it is.
///
/// # Errors
///
/// A cancel and an empty fuel tank; those of the domains.
pub fn sheet_on_whole_base(k: &Kernel, mut sheet: Surface, whole: &Surface) -> Result<Surface> {
    let longer = match (sheet.offset_definition(), sheet.kind()) {
        (Some(definition), SurfaceKind::BSpline(net)) => definition.on_base(k, whole, net)?,
        _ => None,
    };
    if let Some(definition) = longer {
        sheet.set_offset_definition(definition);
    }
    Ok(sheet)
}

/// Marks `definition` as built with "Certify geometry" off: its stated bound taken as it is,
/// not proved (a record's face the caller names so, `adopt_unchecked_definitions`).
pub(crate) fn mark_uncertified(definition: &mut OffsetDefinition) {
    definition.uncertified = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelOptions;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::offset::construction::sheets::certified_offset;
    use crate::surface::procedural_blend::convert::{
        definition_surface, face_definition, offset_record_bound, surface_of, surface_record,
    };
    use crate::surface::procedural_blend::record::{FaceDefinition, NurbsSurfaceRecord};

    /// The quadratic Bezier `(-10, 0), (0, 10), (10, 0)` in xy extruded 20 along z.
    fn parabola() -> Nurb {
        let net = [(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)]
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 20.0, NOW)])
            .collect();
        Nurb::new(
            net,
            2,
            1,
            vec![0., 0., 0., 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap()
    }

    /// The parabola's certified offset by 2, wrapped with its definition, and its bound.
    fn sheet(k: &Kernel) -> (Surface, f64) {
        let base = parabola();
        let made = certified_offset(k, &base, 2.0, 1e-6).unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(base, false));
        let net = BSplineSurface::from_nurb(made.surface.clone(), false);
        let bound = sheet_bound(k, &base, &net, 2.0).unwrap();
        let s = certified_sheet_surface(made.surface, base, 2.0, bound).unwrap();
        (s, bound)
    }

    /// A sheet made on a part of a surface says it is of the whole surface
    /// ([`sheet_on_whole_base`]), also where the cut moved the part's knots by rounding, so that
    /// the net's patches end beside the whole's knots, not on them: the offset of the sheet then
    /// runs over all of it. A surface that is no longer one stays out, and so does one the net is
    /// not the offset of (the same parabola 1 further along y): the sheet is as it was.
    #[test]
    fn a_sheet_made_on_a_part_is_of_the_whole_surface() {
        let k = Kernel::default();
        // the parabola's extrusion, its v the height, in patches between these heights, the
        // lowest where an earlier cut just under the knot at 1 left it
        let heights = [0.99998, 1.0, 5.0 / 3.0, 10.0 / 3.0, 20.0];
        let whole = |y0: f64| {
            let net = [(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)]
                .iter()
                .map(|&(x, y)| heights.map(|z| CPoint::new(x, y + y0, z, NOW)).to_vec())
                .collect();
            let [bottom, inner @ .., top] = heights;
            let mut v = vec![bottom, bottom];
            v.extend(inner);
            v.extend([top, top]);
            let nurb = Nurb::new(net, 2, 1, vec![0., 0., 0., 1., 1., 1.], v).unwrap();
            Surface::from(BSplineSurface::from_nurb(nurb, false))
        };
        let nurb = |s: &Surface| match s.kind() {
            SurfaceKind::BSpline(b) => b.gw_nurb().unwrap().clone(),
            other => panic!("a B-spline surface, not {other:?}"),
        };
        // a part cut nearer that knot: a cut that close under a knot ends a little below it, by a
        // step scaled to where it was asked for, so rounding steps beside the first cut's end. It
        // is taken at that end and the part scaled back, which moves the inner knots
        let inner = |s: &Surface| nurb(s).v_knots().get(2..5).unwrap().to_vec();
        let part = (1..100)
            .map(|i| {
                let mut part = whole(0.0);
                let bottom = 1.0 - f64::from(i) * 1e-9;
                part.trim_with_domain(&k, &mut Extent2d::from_bounds(0.0, bottom, 1.0, 15.0))
                    .unwrap();
                part
            })
            .find(|part| inner(part) != inner(&whole(0.0)))
            .expect("a cut that moves a knot by rounding");
        let made = certified_offset(&k, &nurb(&part), 2.0, 1e-6).unwrap();
        let net = BSplineSurface::from_nurb(made.surface.clone(), false);
        let bound = sheet_bound(&k, &part, &net, 2.0).unwrap();
        let sheet = certified_sheet_surface(made.surface, part.clone(), 2.0, bound).unwrap();
        assert!(
            sheet_bound(&k, &whole(0.0), &net, 2.0).is_err(),
            "the net's patches end beside the whole's knots"
        );

        let top = |s: &Surface| {
            let moved = s.create_offset_surface(&k, 1.0, 1e-6).unwrap().unwrap();
            moved.natural_uv_domain_with_nurb(&k).unwrap().max().y
        };
        let cut_at = part.natural_uv_domain_with_nurb(&k).unwrap().max().y;
        assert!((top(&sheet) - cut_at).abs() < 1e-12);
        let of_whole = sheet_on_whole_base(&k, sheet.clone(), &whole(0.0)).unwrap();
        assert!((top(&of_whole) - 20.0).abs() < 1e-12);
        let proved = of_whole.offset_definition().unwrap().bound();
        assert!(
            proved <= 1e-6,
            "the same surface but for rounding: {proved:e}"
        );
        // the whole offset by 2 + 1, at the top of the parabola (y = 5), above the cut
        let moved = of_whole
            .create_offset_surface(&k, 1.0, 1e-6)
            .unwrap()
            .unwrap();
        let at = moved.evaluate_point(&k, Point2::new(0.5, 19.0)).unwrap();
        let side = at.y - 5.0;
        assert!(
            (side.abs() - 3.0).abs() < 1e-9 && at.x.abs() < 1e-9 && (at.z - 19.0).abs() < 1e-9,
            "{at:?}"
        );

        let same = sheet_on_whole_base(&k, sheet.clone(), &part).unwrap();
        assert!((top(&same) - cut_at).abs() < 1e-12);
        let elsewhere = sheet_on_whole_base(&k, sheet, &whole(1.0)).unwrap();
        assert!((top(&elsewhere) - cut_at).abs() < 1e-12);
    }

    /// check-once: a certified offset sheet has a content digest (the body check keeps its faces
    /// clean): the same for its copy, another for an offset by another distance, and its net
    /// alone (no definition) another again.
    #[test]
    fn an_offset_sheet_has_a_digest_of_its_definition_and_net() {
        use crate::geom::content::{Content, Digest};
        let k = Kernel::default();
        let digest = |s: &Surface| {
            let mut d = Digest::new();
            s.content(&mut d).map(|()| d.finish())
        };
        let (s, _) = sheet(&k);
        let a = digest(&s);
        assert!(a.is_some(), "a certified sheet has a digest");
        assert_eq!(a, digest(&s.clone()), "its copy has the same");
        let base = parabola();
        let made = certified_offset(&k, &base, 2.5, 1e-6).unwrap();
        let base_s = Surface::from(BSplineSurface::from_nurb(base, false));
        let net = BSplineSurface::from_nurb(made.surface.clone(), false);
        let bound = sheet_bound(&k, &base_s, &net, 2.5).unwrap();
        let other = certified_sheet_surface(made.surface, base_s, 2.5, bound).unwrap();
        assert!(digest(&other).is_some());
        assert_ne!(a, digest(&other), "another distance, another digest");
        let SurfaceKind::BSpline(bare) = s.kind() else {
            panic!("a certified sheet is a B-spline net");
        };
        assert_ne!(
            a,
            digest(&Surface::from(bare.clone())),
            "the net without its definition is another content"
        );
    }

    /// check-once: a bound the builder took on every patch of the net it made, kept with
    /// `keep_sheet_bound`, is what the sheet's proof reads back on that kernel: the same bits, one
    /// hit, no proof run.
    #[test]
    fn a_sheet_bound_the_builder_kept_is_read_not_proved() {
        use crate::geom::certificates::lock;
        let base = parabola();
        let made = certified_offset(&Kernel::default(), &base, 2.0, 1e-6).unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(base, false));
        let net = BSplineSurface::from_nurb(made.surface.clone(), false);
        let proved = sheet_bound(&Kernel::default(), &base, &net, 2.0).unwrap();
        let told = Kernel::default();
        keep_sheet_bound(&told, &base, &net, 2.0, proved);
        let before = lock(&told).counts();
        let read = sheet_bound(&told, &base, &net, 2.0).unwrap();
        assert_eq!(read.to_bits(), proved.to_bits());
        assert_eq!(
            lock(&told).counts(),
            (before.0 + 1, before.1),
            "read, not proved"
        );
    }

    /// A certified sheet's mirror image keeps its definition: the mirrored base's offset the other
    /// way along its own normal, at the same parameters, its net within the bound, which proves
    /// again on the mirrored numbers. In planes along the axes and in a tilted one off the origin,
    /// of a sheet as made and of one with its u and v swapped. An offset of the mirror image is
    /// the mirror image of the offset the other way.
    #[test]
    fn a_mirrored_sheet_keeps_its_definition() {
        let k = Kernel::default();
        let (c, s) = (0.6, 0.8);
        let planes = [
            Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y),
            Axis2Placement::new(Vec3::new(1.0, 2.0, 3.0), Vec3::Y, Vec3::Z),
            Axis2Placement::new(
                Vec3::new(5.0, -7.0, 11.0),
                Vec3::new(c, s, 0.0),
                Vec3::new(-s * c, c * c, s),
            ),
        ];
        for (i, plane) in planes.iter().enumerate() {
            for swapped in [false, true] {
                let (mut from, _) = sheet(&k);
                if swapped {
                    from.swap_uv(&k).unwrap();
                }
                let image = from.create_mirror_surface(&k, plane).unwrap();
                let definition = image.offset_definition().expect("the definition is kept");
                assert_eq!(definition.distance(), -2.0, "plane {i}");
                assert!(!definition.is_uncertified());
                let SurfaceKind::BSpline(net) = image.kind() else {
                    panic!("the mirrored net");
                };
                assert!(definition.recertify(&k, net).unwrap() < 1e-6, "plane {i}");
                assert!(worst(&k, &image) <= definition.bound(), "plane {i}");
                let moved = image
                    .create_offset_surface(&k, -1.0, 1e-6)
                    .unwrap()
                    .unwrap();
                let other = from.create_offset_surface(&k, 1.0, 1e-6).unwrap().unwrap();
                let domain = from.natural_uv_domain_with_nurb(&k).unwrap();
                for (fu, fv) in [(0.1, 0.2), (0.5, 0.5), (0.8, 0.05)] {
                    let uv = domain.evaluate(fu, fv);
                    let want = plane.mirror_point(other.evaluate_point(&k, uv).unwrap());
                    let off = (moved.evaluate_point(&k, uv).unwrap() - want).length();
                    assert!(off < 1e-10, "plane {i} at {uv:?}: {off:e}");
                }
            }
        }
    }

    /// solidcraft#33512: a dome's sheet at 2, reversed in u or v, in both, or with u and v swapped
    /// since, offset by 3 more: the dome's own 4 x 4 net, at the distance 5 along the normal it then
    /// has (each reversal and a swap turn it over), and every point 5 from the dome.
    #[test]
    fn a_turned_sheet_of_a_dome_is_offset_from_the_dome() {
        type Turn = fn(&mut Surface, &Kernel) -> Result<()>;
        // the dome's parameters at the turned sheet's
        type Back = fn(Point2) -> Point2;
        let k = Kernel::default();
        let net = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let inner = [i, j].iter().all(|x| (1..3).contains(x));
                        let z = if inner { 9.0 } else { 0.0 };
                        CPoint::new(20.0 * f64::from(i), 20.0 * f64::from(j), z, NOW)
                    })
                    .collect()
            })
            .collect();
        let ends = vec![0., 0., 0., 0., 1., 1., 1., 1.];
        let dome = Nurb::new(net, 3, 3, ends.clone(), ends).unwrap();
        let made = certified_offset(&k, &dome, 2.0, 1e-6).unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(dome, false));
        let net = BSplineSurface::from_nurb(made.surface.clone(), false);
        let bound = sheet_bound(&k, &base, &net, 2.0).unwrap();
        let sheet = certified_sheet_surface(made.surface, base.clone(), 2.0, bound).unwrap();
        let turns: [(&str, f64, Turn, Back); 5] = [
            ("as made", 1.0, |_, _| Ok(()), |q| q),
            (
                "reversed in u",
                -1.0,
                |s, k| s.reverse(k, SurfParamType::U),
                |q| Point2::new(1.0 - q.x, q.y),
            ),
            (
                "reversed in v",
                -1.0,
                |s, k| s.reverse(k, SurfParamType::V),
                |q| Point2::new(q.x, 1.0 - q.y),
            ),
            (
                "reversed in both",
                1.0,
                |s, k| {
                    s.reverse(k, SurfParamType::U)?;
                    s.reverse(k, SurfParamType::V)
                },
                |q| Point2::new(1.0 - q.x, 1.0 - q.y),
            ),
            ("swapped", -1.0, Surface::swap_uv, |q| Point2::new(q.y, q.x)),
        ];
        for (name, side, turn, back) in turns {
            let mut s = sheet.clone();
            turn(&mut s, &k).unwrap();
            assert!(s.offset_definition().is_some(), "{name}: the definition");
            let moved = s
                .create_offset_surface(&k, side * 3.0, 1e-6)
                .unwrap()
                .unwrap();
            let SurfaceKind::OffsetSurface(offset) = moved.kind() else {
                panic!("{name}: an offset surface");
            };
            assert_eq!(offset.offset_distance(), side * 5.0, "{name}");
            let SurfaceKind::BSpline(of) = offset.base_surface().kind() else {
                panic!("{name}: of the dome's net");
            };
            let of = of.gw_nurb().unwrap();
            assert_eq!((of.n(), of.m(), of.degrees()), (3, 3, (3, 3)), "{name}");
            for i in 0..=8 {
                for j in 0..=8 {
                    let q = Point2::new(f64::from(i) / 8.0, f64::from(j) / 8.0);
                    let on = back(q);
                    let d = base
                        .evaluate(&k, on, 1, 1, EvaluateFlags::default())
                        .unwrap();
                    let n = d[1][0].cross(d[0][1]);
                    let want = d[0][0] + n * (5.0 / n.length());
                    let off = (moved.evaluate_point(&k, q).unwrap() - want).length();
                    assert!(off < 1e-10, "{name} at {q:?}: {off:e}");
                    // and the sheet it was moved from is 2 from the dome, within its bound
                    let want = d[0][0] + n * (2.0 / n.length());
                    let off = (s.evaluate_point(&k, q).unwrap() - want).length();
                    assert!(off <= bound + 1e-12, "{name}, the sheet at {q:?}: {off:e}");
                }
            }
        }
    }

    /// Moved back by its own distance, a sheet is its base bit for bit, two knots nearer each other
    /// than a plain copy leaves them included.
    #[test]
    fn a_sheet_moved_back_is_its_base_with_its_close_knots() {
        let k = Kernel::default();
        let (u, v) = (
            [0.0, 0.0, 0.0, 0.5, 0.500_000_001, 1.0, 1.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
        );
        let net = [0.0, 0.2, 0.5, 0.8, 1.0]
            .map(|x: f64| [0.0, 1.0].map(|y| CPoint::new(x, y, x * x, NOW)).to_vec())
            .to_vec();
        let nurb = Nurb::new(net, 2, 1, u.to_vec(), v.to_vec()).unwrap();
        let definition = OffsetDefinition {
            base: Surface::from(BSplineSurface::keeping_knots(&nurb)),
            distance: 2.0,
            bound: 0.0,
            map: OffsetMap::default(),
            uncertified: false,
        };
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let back = definition.offset_by(&k, &domain, -2.0, 1e-6);
        let back = back.unwrap().unwrap();
        let SurfaceKind::BSpline(back) = back.kind() else {
            panic!("the base is a net");
        };
        let back = back.gw_nurb().unwrap();
        assert_eq!((back.u_knots(), back.v_knots()), (&u[..], &v[..]));
        assert_eq!(back.cpts(), nurb.cpts());
    }

    /// solidcore#3307, solidcraft#33512: an offset of a sheet is its base's by the two distances
    /// together, whatever was done to the sheet's parameters since it was certified: as made, cut,
    /// reversed either way or both, swapped, or on another domain. The parabola's sheet at 2 moved
    /// `by` along its net's normal is, at the net's parameters, the net's definition point moved
    /// `by` along the definition's normal there (the base's, turned over by each reversal and by a
    /// swap). It keeps the base's patches (one), not the net's, and by the first distance back it
    /// is the base.
    #[test]
    fn an_offset_of_a_sheet_is_its_bases_offset_by_both_distances() {
        type Turn = fn(&mut Surface, &Kernel) -> Result<()>;
        let turns: [(&str, Turn); 7] = [
            ("as made", |_, _| Ok(())),
            ("cut", |s, k| {
                s.trim_with_domain(k, &mut Extent2d::from_bounds(0.25, 0.0, 0.75, 0.5))
            }),
            ("reversed in u", |s, k| s.reverse(k, SurfParamType::U)),
            ("reversed in v", |s, k| s.reverse(k, SurfParamType::V)),
            ("reversed in both", |s, k| {
                s.reverse(k, SurfParamType::U)?;
                s.reverse(k, SurfParamType::V)
            }),
            ("swapped", Surface::swap_uv),
            ("reversed, on another domain and swapped", |s, k| {
                s.reverse(k, SurfParamType::U)?;
                s.reparameterize(k, &Extent2d::from_bounds(3.0, -1.0, 7.0, 1.0))?;
                s.swap_uv(k)
            }),
        ];
        let k = Kernel::default();
        for (name, turn) in turns {
            let (mut s, _) = sheet(&k);
            turn(&mut s, &k).unwrap();
            let definition = s
                .offset_definition()
                .expect("the sheet keeps its definition");
            let domain = s.natural_uv_domain_with_nurb(&k).unwrap();
            // the definition's normal at the net's parameters
            let at = |uv: Point2| {
                let d = definition
                    .evaluate_definition_partials(&k, uv, 1, 1)
                    .unwrap();
                let n = d[1][0].cross(d[0][1]);
                (d[0][0], n / n.length())
            };
            for by in [1.0, -0.5] {
                let moved = s.create_offset_surface(&k, by, 1e-6).unwrap().unwrap();
                assert!(!s.offset_collapses(&k, by, 1e-6).unwrap(), "{name}");
                // past the net too, as far as the base runs
                let all = moved.natural_uv_domain_with_nurb(&k).unwrap();
                let grown = if name == "cut" { 2.0 } else { 1.0 };
                assert!(
                    (all.size().x - grown * domain.size().x).abs() < 1e-12,
                    "{name}"
                );
                assert!(
                    (all.size().y - grown * domain.size().y).abs() < 1e-12,
                    "{name}"
                );
                for (fu, fv) in [(0.1, 0.2), (0.5, 0.5), (0.35, 0.9), (0.8, 0.05)] {
                    let uv = all.evaluate(fu, fv);
                    let (p, n) = at(uv);
                    let got = moved.evaluate_point(&k, uv).unwrap();
                    let off = (got - (p + n * by)).length();
                    assert!(off < 1e-10, "{name} by {by} at {uv:?}: {off:e}");
                }
                let SurfaceKind::OffsetSurface(offset) = moved.kind() else {
                    panic!("{name}: an offset surface");
                };
                let SurfaceKind::BSpline(base) = offset.base_surface().kind() else {
                    panic!("{name}: of the base's net");
                };
                let (p, q) = base.gw_nurb().unwrap().degrees();
                assert_eq!(
                    p.max(q),
                    2,
                    "{name}: the parabola's own net, not the sheet's cubic"
                );
            }
            // back by the first distance, along the normal the sheet now has
            let mid = domain.evaluate(0.5, 0.5);
            let out = at(mid).1.y;
            let base_out = {
                let (fresh, _) = sheet(&k);
                let d = fresh.offset_definition().unwrap();
                let p = d.evaluate_definition(&k, Point2::new(0.5, 0.5)).unwrap();
                p.y - 5.0
            };
            let back = -2.0 * (out * base_out).signum();
            let base = s.create_offset_surface(&k, back, 1e-6).unwrap().unwrap();
            assert!(
                matches!(base.kind(), SurfaceKind::BSpline(_)),
                "{name}: the base itself"
            );
        }
    }

    /// 35 parameters off any grid the certificate used: the largest `|net - definition|`.
    fn worst(k: &Kernel, s: &Surface) -> f64 {
        let def = s.offset_definition().unwrap();
        let mut most = 0.0_f64;
        for i in 0..35 {
            let t = f64::from(i);
            let uv = Point2::new((0.0137 + t * 0.0281) % 1.0, (0.311 + t * 0.6180) % 1.0);
            let net = s.evaluate(k, uv, 0, 0, EvaluateFlags::default()).unwrap()[0][0];
            let on = def.evaluate_definition(k, uv).unwrap();
            most = most.max((net - on).length());
        }
        most
    }

    /// The net as a reader builds it from the face's stored numbers, and the definition the
    /// writer records for `s`.
    fn written(k: &Kernel, s: &Surface) -> (FaceDefinition, Surface) {
        let SurfaceKind::BSpline(net) = s.kind() else {
            panic!("a certified sheet is a B-spline net");
        };
        let rec = face_definition(k, s)
            .unwrap()
            .expect("a certified sheet's definition is recorded");
        let json = serde_json::to_string(&rec).unwrap();
        let rec = serde_json::from_str(&json).unwrap();
        (
            rec,
            Surface::from(surface_of(&surface_record(net).unwrap()).unwrap()),
        )
    }

    #[test]
    fn a_certified_sheet_keeps_its_offset_definition() {
        let k = Kernel::new(&KernelOptions::default());
        let (s, bound) = sheet(&k);
        assert!(bound > 0.0);
        assert_eq!(s.certified_bound(), bound);
        assert!(s.procedural_definition().is_some());
        assert!(s.procedural_blend().is_none());
        let e = worst(&k, &s);
        assert!(e <= bound, "{e} past {bound}");
        // the definition is the offset: 2 from the base along its normal
        let def = s.offset_definition().unwrap();
        let uv = Point2::new(0.5, 0.5);
        let p = def
            .base()
            .evaluate(&k, uv, 0, 0, EvaluateFlags::default())
            .unwrap()[0][0];
        let q = def.evaluate_definition(&k, uv).unwrap();
        assert!(((q - p).length() - 2.0).abs() < 1e-12);
    }

    #[test]
    fn a_read_sheet_is_certified_again_and_a_moved_one_is_refused() {
        let k = Kernel::new(&KernelOptions::default());
        let (s, bound) = sheet(&k);
        let (rec, net) = written(&k, &s);
        let read = definition_surface(&k, &rec, &net).unwrap().unwrap();
        assert_eq!(read.certified_bound(), bound);
        assert!(worst(&k, &read) <= bound);
        // one control point moved by 1e-3 is past the bound: refused, not kept
        let SurfaceKind::BSpline(net_nurb) = net.kind() else {
            panic!("a B-spline net");
        };
        let mut moved = surface_record(net_nurb).unwrap();
        moved.points[0][2] += 1e-3;
        let moved = Surface::from(surface_of(&moved).unwrap());
        let FaceDefinition::Offset(stored) = &rec else {
            panic!("an offset");
        };
        let bound = stored.bound;
        assert!(
            matches!(definition_surface(&k, &rec, &moved), Ok(Err(eps)) if eps > bound),
            "a moved net is not certified within the stored bound"
        );
        // the distance changed by 1e-3: refused too
        let mut shifted = rec.clone();
        if let FaceDefinition::Offset(o) = &mut shifted {
            o.distance += 1e-3;
        }
        assert!(
            matches!(definition_surface(&k, &shifted, &net), Ok(Err(eps)) if eps > bound),
            "a changed distance is not certified within the stored bound"
        );
    }

    /// A base with an interior knot at 1/3 and the sheet reversed in u (map `a = 1, b = -1`): the
    /// writer proves the bound from the reversed net and map it writes, and the reader proves the
    /// same, so the sheet goes round.
    #[test]
    fn a_reversed_sheet_on_a_base_knotted_at_a_third_goes_round() {
        use crate::nurbs::b_spline_surface::p1::SurfParamType;
        use crate::nurbs::srf_basic::Direction;
        use crate::nurbs::srf_tool::p1::insert_knot;
        let k = Kernel::new(&KernelOptions::default());
        let base = insert_knot(&parabola(), 1.0 / 3.0, 1, Direction::U).unwrap();
        let made = certified_offset(&k, &base, 2.0, 1e-6).unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(base, false));
        let net = BSplineSurface::from_nurb(made.surface.clone(), false);
        let bound = sheet_bound(&k, &base, &net, 2.0).unwrap();
        let mut s = certified_sheet_surface(made.surface, base, 2.0, bound).unwrap();
        s.reverse(&k, SurfParamType::U).unwrap();
        let (rec, net) = written(&k, &s);
        let FaceDefinition::Offset(stored) = &rec else {
            panic!("an offset");
        };
        assert_eq!(stored.map.b[0], -1.0);
        let read = definition_surface(&k, &rec, &net).unwrap().unwrap();
        assert_eq!(read.certified_bound(), stored.bound);
        assert!(worst(&k, &read) <= stored.bound);
    }

    #[test]
    fn the_definition_follows_a_motion_and_a_uniform_scale() {
        let k = Kernel::new(&KernelOptions::default());
        let (mut s, bound) = sheet(&k);
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let place = Axis2Placement::new(
            Point3::new(3.0, -4.0, 5.0),
            Vec3::new(c, c, 0.0),
            Vec3::new(-c, c, 0.0),
        );
        s.transform(&k, &place, Some(Vec3::new(2.0, 2.0, 2.0)))
            .unwrap();
        let def = s.offset_definition().unwrap();
        assert_eq!(def.distance(), 4.0);
        let b = s.certified_bound();
        assert!(b >= 2.0 * bound, "{b} vs {bound}");
        let e = worst(&k, &s);
        assert!(e <= b, "{e} past {b}");
    }

    /// A turn read off a matrix scales by its rows' lengths, 1 to rounding only: the definition
    /// follows it, its net within the bound, as far as the lengths are 1 within `EFF_ZERO`.
    #[test]
    fn the_definition_follows_a_turn_whose_scale_is_one_to_rounding() {
        let k = Kernel::default();
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let place = Axis2Placement::new(
            Vec3::new(3.0, -4.0, 5.0),
            Vec3::new(c, c, 0.0),
            Vec3::new(-c, c, 0.0),
        );
        let scale = Vec3::new(1.0 - f64::EPSILON / 2.0, 1.0, 1.0 + f64::EPSILON);
        let (mut s, bound) = sheet(&k);
        s.transform(&k, &place, Some(scale)).unwrap();
        assert!(s.offset_definition().is_some(), "the definition is kept");
        assert!(s.certified_bound() >= bound && s.certified_bound() < 1.01 * bound + 1e-12);
        assert!(worst(&k, &s) <= s.certified_bound());
        let (mut s, _) = sheet(&k);
        s.transform(&k, &place, Some(Vec3::new(1.0, 1.0, 1.0 + 1e-6)))
            .unwrap();
        assert!(s.offset_definition().is_none());
    }

    #[test]
    fn a_non_uniform_scale_drops_the_definition() {
        let k = Kernel::new(&KernelOptions::default());
        let (mut s, _) = sheet(&k);
        s.transform(
            &k,
            &Axis2Placement::IDENTITY,
            Some(Vec3::new(1.0, 2.0, 1.0)),
        )
        .unwrap();
        assert!(s.offset_definition().is_none());
        assert_eq!(s.certified_bound(), 0.0);
    }

    /// #28777: before the certificate counted its rounding, a record stated the bound without it,
    /// below what is proved now. Such a record reads back with its definition, on the bound proved
    /// now, also with "Certify geometry" off and proved after; one ulp less is no bound that was
    /// ever stated for these numbers, and is refused as a net past its bound.
    #[test]
    fn a_bound_stated_before_its_rounding_counted_reads_back() {
        let k = Kernel::new(&KernelOptions::default());
        let (s, bound) = sheet(&k);
        let (mut rec, net) = written(&k, &s);
        let SurfaceKind::BSpline(g) = net.kind() else {
            panic!("a B-spline net");
        };
        let FaceDefinition::Offset(o) = &mut rec else {
            panic!("an offset");
        };
        let def = OffsetDefinition::from_record(&k, o).unwrap();
        let old = net_bound_with(
            &k,
            &def.base,
            g,
            &def.map,
            def.distance,
            offset_net_bound_unrounded,
        )
        .unwrap();
        assert!(0.0 < old && old < bound, "{old} vs {bound}");
        o.bound = old;
        let read = definition_surface(&k, &rec, &net)
            .unwrap()
            .unwrap_or_else(|proved| panic!("proved {proved} past {old}"));
        assert_eq!(read.certified_bound(), bound);
        assert_eq!(read.offset_definition().unwrap().distance, 2.0);
        let mut fast = Kernel::new(&KernelOptions::default());
        fast.certify_geometry = false;
        let read = definition_surface(&fast, &rec, &net).unwrap().unwrap();
        let mut unproved = read.offset_definition().unwrap().clone();
        assert!(unproved.is_uncertified() && unproved.bound() == old);
        assert!(!matches!(
            unproved.prove_in_place(&k, g).unwrap(),
            Proof::NotProved
        ));
        assert!(!unproved.is_uncertified() && unproved.bound() == bound);
        let FaceDefinition::Offset(o) = &mut rec else {
            panic!("an offset");
        };
        o.bound = old.next_down();
        assert_eq!(
            definition_surface(&k, &rec, &net).unwrap().unwrap_err(),
            bound
        );
    }

    /// #28777: offsets of a base whose weights are all 0.77, or are on its first patch alone, 1 km
    /// from the origin and fitted to 1e-8, with the bounds 0.69.0 stated: written by that release's
    /// kernel. It divided a base patch's one weight out before it took the bound, so the bound
    /// comes back bit for bit only on the divided numbers. Each record reads back with its
    /// definition, on the bound proved now.
    #[test]
    fn a_bound_0_69_0_stated_on_a_base_of_one_weight_reads_back() {
        #[derive(serde::Deserialize)]
        struct Written {
            name: String,
            definition: FaceDefinition,
            net: NurbsSurfaceRecord,
        }
        let records: Vec<Written> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/issue_28777_constant_weight_offsets_0_69_0.json"
        )))
        .unwrap();
        assert_eq!(records.len(), 2);
        let k = Kernel::new(&KernelOptions::default());
        for Written {
            name,
            definition,
            net,
        } in records
        {
            let net = Surface::from(surface_of(&net).unwrap());
            let (SurfaceKind::BSpline(g), FaceDefinition::Offset(o)) = (net.kind(), &definition)
            else {
                panic!("{name}: an offset's B-spline net");
            };
            let def = OffsetDefinition::from_record(&k, o).unwrap();
            let by = |bound| net_bound_with(&k, &def.base, g, &def.map, def.distance, bound);
            let old = by(offset_net_bound_unrounded).unwrap();
            assert_eq!(old.to_bits(), o.bound.to_bits(), "{name}: {old}");
            let proved = by(offset_net_bound).unwrap();
            assert!(o.bound < proved, "{name}: {proved} within {}", o.bound);
            let read = definition_surface(&k, &definition, &net)
                .unwrap()
                .unwrap_or_else(|e| panic!("{name}: proved {e} past {}", o.bound));
            assert_eq!(read.certified_bound(), proved, "{name}");
        }
    }

    #[test]
    fn an_offset_by_zero_is_refused_when_read() {
        let k = Kernel::new(&KernelOptions::default());
        let (s, _) = sheet(&k);
        let (mut rec, net) = written(&k, &s);
        if let FaceDefinition::Offset(o) = &mut rec {
            o.distance = 0.0;
        }
        assert!(definition_surface(&k, &rec, &net).is_err());
    }

    /// The sheet's net with every control point's weight set to `w` (`w = 1`: the same points, stored
    /// rational; else the homogeneous points scaled by `w`).
    fn weighted(k: &Kernel, s: &Surface, w: f64) -> (FaceDefinition, Surface) {
        let (rec, net) = written(k, s);
        let SurfaceKind::BSpline(net_nurb) = net.kind() else {
            panic!("a B-spline net");
        };
        let g = net_nurb.gw_nurb().unwrap();
        let rows: Vec<Vec<CPoint>> = g
            .cpts()
            .iter()
            .map(|r| {
                r.iter()
                    .map(|p| CPoint::new(w * p.x, w * p.y, w * p.z, w))
                    .collect()
            })
            .collect();
        let (du, dv) = g.degrees();
        let rational = Nurb::new(rows, du, dv, g.u_knots().to_vec(), g.v_knots().to_vec()).unwrap();
        assert!(rational.is_rational());
        (
            rec,
            Surface::from(BSplineSurface::from_nurb(rational, false)),
        )
    }

    /// #28775: a rational net is certified as one (the offset of a surface of revolution is
    /// built as its base's circles turned). A net stored with every weight 2 and its homogeneous
    /// points doubled is the same surface: its patches' points are the polynomial net's again
    /// (a uniform weight divides out exactly), so it is certified with the bound it was written
    /// with and reads back with its definition.
    #[test]
    fn a_net_with_a_uniform_weight_is_certified_as_the_surface_it_is() {
        let k = Kernel::new(&KernelOptions::default());
        let (s, bound) = sheet(&k);
        let (rec, net) = weighted(&k, &s, 2.0);
        let read = definition_surface(&k, &rec, &net)
            .unwrap()
            .unwrap_or_else(|proved| panic!("proved {proved} past {bound}"));
        assert_eq!(read.certified_bound(), bound);
        let definition = read.offset_definition().expect("the definition is kept");
        assert_eq!(definition.distance, 2.0);
    }

    /// A net stored with every weight exactly one is the polynomial net: it is certified, and
    /// reads back with the definition it was written with.
    #[test]
    fn a_net_with_every_weight_one_is_certified_as_the_polynomial_it_is() {
        let k = Kernel::new(&KernelOptions::default());
        let (s, bound) = sheet(&k);
        let (rec, unit) = weighted(&k, &s, 1.0);
        let read = definition_surface(&k, &rec, &unit)
            .unwrap()
            .unwrap_or_else(|proved| panic!("proved {proved} past {bound}"));
        assert_eq!(read.certified_bound(), bound);
        let definition = read.offset_definition().expect("the definition is kept");
        assert_eq!(definition.distance, 2.0);
    }

    /// #24991: a sheet moved by a rigid motion (here translated 10 000 along x) is proved again
    /// for its moved numbers. The move rounds every number, so the reader's proof of the moved
    /// numbers is not the unmoved one: here it comes out about 2e-12 above it, and the unmoved
    /// bound, kept as it was, is refused by the reader. A moved record stores the reader's proof
    /// of its moved numbers ([`offset_record_bound`]), as the kernel's writer does: a reader on a
    /// kernel of its own proves the same, bit for bit, and takes the face.
    #[test]
    fn a_moved_sheet_stores_its_readers_proof_of_the_moved_numbers() {
        let k = Kernel::new(&KernelOptions::default());
        let (s, bound) = sheet(&k);
        let mut moved = s.clone();
        let shift = Axis2Placement::new(
            Point3::new(10_000.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        moved.transform(&k, &shift, None).unwrap();
        let (rec, net) = written(&k, &moved);
        let FaceDefinition::Offset(stored) = &rec else {
            panic!("an offset");
        };
        let SurfaceKind::BSpline(nurb) = net.kind() else {
            panic!("a B-spline net");
        };
        let numbers = surface_record(nurb).unwrap();
        // the writer's bound is the one a record moved outside the kernel stores
        assert_eq!(
            offset_record_bound(&k, stored, &numbers).unwrap().to_bits(),
            stored.bound.to_bits()
        );
        // a reader on a kernel of its own (nothing remembered) proves it again, bit for bit
        let fresh = Kernel::new(&KernelOptions::default());
        assert_eq!(
            offset_record_bound(&fresh, stored, &numbers)
                .unwrap()
                .to_bits(),
            stored.bound.to_bits()
        );
        let read = definition_surface(&fresh, &rec, &net).unwrap().unwrap();
        assert_eq!(read.certified_bound(), stored.bound);
        // the moved numbers prove above the unmoved bound: kept as it was, it is refused
        assert!(stored.bound > bound, "{} vs {bound}", stored.bound);
        let mut kept = rec.clone();
        if let FaceDefinition::Offset(o) = &mut kept {
            o.bound = bound;
        }
        assert!(
            matches!(definition_surface(&fresh, &kept, &net), Ok(Err(eps)) if eps == stored.bound),
            "the unmoved bound is refused for the moved numbers"
        );
    }
}
