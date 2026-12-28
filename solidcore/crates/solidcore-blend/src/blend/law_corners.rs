//! A variable round's law corners (opt-in, not upstream): where the radius law has a
//! corner, the round's exact pieces on either side, how the corner ball's two touch
//! circles lie (a dip or a peak), the corner ball's zone at a dip, and the crossing curve
//! between rail points at a peak.
//!
//! Not in the pinned upstream: the SolidCraft fork's law corners (tangency-labs/smlib#79,
//! 7babe17, 58d03ef and 62fcc82; WR-685's law-corner addendum, #2273). The round is the union of its balls: each side of a law
//! corner is skinned on its own and ends on the corner ball's touch circle of its own
//! side, through the same two rail points. Where the law dips the circle after lies ahead
//! of the one before and the ball's own sphere fills the zone between them; where it
//! peaks the sides run past each other and meet along their crossing curve.
//!
//! | Rust                         | Fork                                                     |
//! |------------------------------|----------------------------------------------------------|
//! | [`LawCornerPieces`]          | `SmLawCornerPieces` (`SmFilletSolver.h`)                 |
//! | [`LawCornerKind`]            | `SmLawCornerPieces::SM_LC_*`                             |
//! | [`LawCorner`]                | one entry of `m_vKinds`, `m_vCentres` and `m_vRadii`     |
//! | [`LawCornerPieces::classify`]| `SmGnSectionFSG::CircleSurface`'s corner loop (`SmFilletSection.cpp`) |
//! | [`find_law_corner_pieces`]   | `SmFilletSolver::FindLawCornerPieces` (58d03ef)          |
//! | [`has_built_law_corners`]    | `SmFilletSolver::HasBuiltLawCorners` (58d03ef)           |
//! | [`sphere_zone`]              | `sm_SphereZone` (`SmFilletExecutive.cpp`)                |
//! | [`curve_between`]            | `sm_CurveBetween` (`SmFilletExecutive.cpp`)              |
//! | [`arc_between`]              | not the fork's (tangency-labs/solidcraft#29648)          |
//!
//! What is in: 6eecf04's trace (the law's
//! corners, [`FilletLaw::corner_parameters`](crate::blend::fillet_standard_solver::p1::FilletLaw::corner_parameters),
//! are through points, and the fillet intersector steps onto them and flushes each span
//! with its own side's tangents, so the round's curves turn there), and its piecewise skin
//! (the round skinned piece by piece between the turns and joined C0 there,
//! [`CircularCrossSectionFsg::piecewise_surface`](crate::blend::fillet_standard_solver::p1::CircularCrossSectionFsg::piecewise_surface)),
//! whose pieces [`LawCornerPieces::classify`] keeps on the solver (the fork's
//! `AddLawCornerPieces`, 7babe17).
//!
//! The executive splits the round's faces at the corners after the merge
//! (`NoteRadiusCornerSurfaces`, `SplitFilletFacesAtRadiusCorners`, 6eecf04, on
//! `SmBrep::SubdivideFaceAtDiscontinuities` and `ReplaceCurve`) and, where a corner dips or
//! peaks, builds the round there as the union of its balls (`BuildLawCorners`, 7babe17
//! with 62fcc82 and 58d03ef): each side its piece, the zone at a dip, the crossing at a
//! peak (the live session's `law_corners`). A round past its faces is built there before it is
//! trimmed at its creases (not the fork's, tangency-labs/solidcraft#29652).
//!
//! Not the fork's (#430): where each piece passes a variable round's definition gate, the
//! pieces are rounds by their definitions, the law trimmed to each piece
//! ([`CircularCrossSectionFsg::piecewise_surface`](crate::blend::fillet_standard_solver::p1::CircularCrossSectionFsg::piecewise_surface)).
//!
//! Not ported yet: the `EaseSetBackSections` refusal of a law-cornered round (58d03ef).
//!
//! Deviations: out-params are return values; `SmLawCornerPieces::Copy` is `Clone`, and the
//! solver's list of kept pieces is a slice the caller owns, so
//! [`find_law_corner_pieces`] returns an index. The fork's three per-corner arrays
//! (`m_vKinds`, `m_vCentres`, `m_vRadii`) are one `Vec<LawCorner>`, so they cannot differ
//! in length. [`sphere_zone`] takes the corner ball's centre and radius, which the fork's
//! `sm_SphereZone` does not, and returns the zone as a [`BallPatch`] that keeps the
//! sphere, where the fork returns a bare `SmBSplineSurface`; the net is the fork's bit for
//! bit, but for weights outside a B-spline surface's range (#24765). The pieces are
//! surfaces, each a round by its definition where it is one (not the fork's, whose pieces
//! are skins, `SmBSplineSurface`; #430), so the fork's per-piece `SER` on a failed cast has
//! no counterpart. No loop depends on input beyond the pieces and knots given.

use crate::blend::fillet_corner::p3::join_with_gap;
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::Curve;
use crate::error::blend::trace::defect;
use crate::error::blend::{SolverFailure, TraceFailure};
use crate::error::{Result, SolidError};
use crate::eval::vec::VecExt;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::{BSplineCurve, KnotType};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData};
use crate::nurbs::srf_basic::{WEIGHT_MAX, WEIGHT_MIN};
use crate::surface::ball_patch::BallPatch;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;

const OP_CLASSIFY: &str = "blend::law_corners::LawCornerPieces::classify";
const OP_ZONE: &str = "blend::law_corners::sphere_zone";

/// How a law corner's two touch circles lie (`SmLawCornerPieces::SM_LC_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LawCornerKind {
    /// `SM_LC_MATCHING`: the two sides end on the same circle (within the tolerance).
    Matching,
    /// `SM_LC_DIP`: the circle after lies ahead of the one before along the rail; the
    /// corner ball's sphere shows between them.
    Dip,
    /// `SM_LC_PEAK`: the circle after lies behind the one before; the sides run past
    /// each other and cross.
    Peak,
}

/// One corner of a radius law: how its touch circles lie, and its ball (the fork keeps the
/// three in parallel arrays of `SmLawCornerPieces`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LawCorner {
    /// `m_vKinds[i]`: how its touch circles lie.
    pub kind: LawCornerKind,
    /// `m_vCentres[i]`: the corner ball's centre.
    pub centre: Point3,
    /// `m_vRadii[i]`: the corner ball's radius.
    pub radius: f64,
}

/// `SmLawCornerPieces`: a round whose radius law has corners, as the exact pieces between
/// them, kept beside the surface joined from them.
#[derive(Debug, Clone, Default)]
pub struct LawCornerPieces {
    /// `m_bTaken`: matched to a fillet geom's surface already ([`find_law_corner_pieces`]).
    pub taken: bool,
    /// `m_vPieces`: the pieces in order along the round: each a round by its definition
    /// where it is one (not the fork's, #430), else its skin, a B-spline surface.
    pub pieces: Vec<Surface>,
    /// `m_vJoinedEnds`: each piece's end in the joined surface's u.
    pub joined_ends: Vec<f64>,
    /// `m_vKinds`, `m_vCentres` and `m_vRadii`: the corners in order along the round, one
    /// between each pair of pieces.
    pub corners: Vec<LawCorner>,
    /// `m_dTol3d`: how near the pieces' sections are to the balls' circles.
    pub tol_3d: f64,
}

/// The arc settings of the circular section the pieces were skinned with (the fork's
/// `SmArcSection`'s `bApproximateArcs` and `dTolPercentRadius`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcApproximation {
    /// `bApproximateArcs`: the arcs are approximated, not exact.
    pub approximate_arcs: bool,
    /// `dTolPercentRadius`: how far an approximated arc may be off, in percent of the
    /// radius.
    pub tol_percent_radius: f64,
}

impl LawCornerPieces {
    /// Whether a corner dips or peaks (`m_vKinds.IsIn(SM_LC_DIP) ||
    /// m_vKinds.IsIn(SM_LC_PEAK)`): the corners the executive builds.
    #[must_use]
    pub fn has_dip_or_peak(&self) -> bool {
        self.corners
            .iter()
            .any(|corner| matches!(corner.kind, LawCornerKind::Dip | LawCornerKind::Peak))
    }

    /// The corners in the joined surface's u, in order: each piece's end but the last's
    /// (not the fork's, #22141). The surface turns there whatever the corner's kind, so its
    /// faces are split there.
    #[must_use]
    pub fn corner_knots(&self) -> Vec<f64> {
        let corners = self.joined_ends.len().saturating_sub(1);
        self.joined_ends.iter().take(corners).copied().collect()
    }

    /// The corner loop of the fork's `SmGnSectionFSG::CircleSurface` (7babe17): `pieces`
    /// the round's pieces skinned between `ends` (the rail's parameters: its start, the
    /// law's corners, its end), `joined_ends` each piece's end in the joined surface's u.
    /// Each corner's ball is centred on `center_line` and runs through the rails; the
    /// side before ends on its touch circle at the corner, the side after starts on its
    /// own. Along `rail1`, the middle of the circle after lies ahead of the middle of the
    /// one before by more than `approx_tol_3d` where the law dips, behind it where it
    /// peaks. The pieces' accuracy is `approx_tol_3d`, or an approximated arc's share of
    /// the largest corner radius when that is more.
    ///
    /// # Errors
    ///
    /// `SM_ERR` where the rail has no direction at a corner or `ends` does not hold a
    /// corner for each pair of pieces; those of `Evaluate` and `EvaluatePoint`.
    pub fn classify(
        k: &Kernel,
        center_line: &BSplineCurve,
        rail1: &BSplineCurve,
        ends: &[f64],
        pieces: Vec<Surface>,
        joined_ends: Vec<f64>,
        approx_tol_3d: f64,
        arcs: ArcApproximation,
    ) -> Result<Self> {
        let mut kept = Self {
            pieces,
            joined_ends,
            ..Self::default()
        };
        for (i, pair) in kept.pieces.windows(2).enumerate() {
            let (Some(&t), [before, after]) = (ends.get(i + 1), pair) else {
                // `ends` is the caller's: one parameter per piece and one more
                return Err(SolidError::blend_trace(
                    OP_CLASSIFY,
                    TraceFailure::LawCornerEndMissing { piece: i },
                ));
            };
            // the fork's `Evaluate(dT, 1, TRUE, ...)`, `bNonZeroTangents` at its default FALSE
            let cent_pv = center_line.evaluate(t, 1, true, false)?;
            let rail_pv = rail1.evaluate(t, 1, true, false)?;
            let (Some(&centre), Some(&rail_point), Some(&along)) =
                (cent_pv.first(), rail_pv.first(), rail_pv.get(1))
            else {
                return Err(defect(
                    OP_CLASSIFY,
                    "an evaluation asked for one derivative returns the point and the derivative",
                ));
            };
            if along.length() <= EFF_ZERO {
                return Err(SolidError::blend_solver(
                    OP_CLASSIFY,
                    SolverFailure::RailTangentZero { t },
                ));
            }
            let along = along / along.length();
            let mut mid = [Point3::ZERO; 2];
            for (j, (side, at)) in [before, after].into_iter().zip(&mut mid).enumerate() {
                let domain = side.natural_uv_domain_with_nurb(k)?;
                let uv = Point2::new(
                    if j == 0 {
                        domain.max().x
                    } else {
                        domain.min().x
                    },
                    0.5 * (domain.min().y + domain.max().y),
                );
                *at = side.evaluate_point(k, uv)?;
            }
            let [mid_before, mid_after] = mid;
            let ahead = (mid_after - mid_before).dot(along);
            let kind = if ahead > approx_tol_3d {
                LawCornerKind::Dip
            } else if ahead < -approx_tol_3d {
                LawCornerKind::Peak
            } else {
                LawCornerKind::Matching
            };
            kept.corners.push(LawCorner {
                kind,
                centre,
                radius: (rail_point - centre).length(),
            });
        }
        // the pieces' sections are the balls' circles within the skin's tolerance, and
        // within the arcs' own where they are approximated (a share of the radius)
        kept.tol_3d = approx_tol_3d;
        if arcs.approximate_arcs {
            for corner in &kept.corners {
                kept.tol_3d = smos_max(kept.tol_3d, 0.01 * arcs.tol_percent_radius * corner.radius);
            }
        }
        Ok(kept)
    }
}

/// `smos_Max` of two doubles.
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `SmFilletSolver::FindLawCornerPieces` (58d03ef): the kept pieces, not matched yet, of
/// a fillet surface joined at each of their corners, marked matched; `None` when there
/// are none. They are matched by the corners, not by the surface: a fillet geom's surface
/// is replaced on the way (extended at its ends, `SmFilletGeom`), keeping its corners, and
/// an extension at an end may add a joint of its own.
///
/// Not the fork's (#22141): a corner is matched to a joint of the surface's net, an
/// interior u knot of multiplicity its u degree (the pieces are joined with no knot
/// removed, [`CircularCrossSectionFsg::piecewise_surface`](crate::blend::fillet_standard_solver::p1::CircularCrossSectionFsg::piecewise_surface)),
/// not to a C0 knot the continuity search finds (`FindKnotsByMaxContinuity`): that search
/// samples the surface and takes a kink whose normals are within one degree for G1, and
/// both sides of a law corner touch its ball, so the normals there differ only by the
/// angle between the two touch circles: a corner where the law's slope jumps a little was
/// missed, and its round left one face that turns inside.
///
/// # Errors
///
/// Those of `GetKnots` and `GetDegree`.
pub fn find_law_corner_pieces(
    k: &Kernel,
    kept: &mut [LawCornerPieces],
    surface: &Surface,
) -> Result<Option<usize>> {
    let found = law_corner_pieces_joined_in(k, kept, surface)?;
    if let Some(pieces) = found.and_then(|i| kept.get_mut(i)) {
        pieces.taken = true;
    }
    Ok(found)
}

/// The match of [`find_law_corner_pieces`], the pieces left unmarked (not the fork's,
/// tangency-labs/solidcraft#29652): which of `kept`, not matched yet, `surface` is joined from.
///
/// # Errors
///
/// Those of `GetKnots` and `GetDegree`.
pub fn law_corner_pieces_joined_in(
    k: &Kernel,
    kept: &[LawCornerPieces],
    surface: &Surface,
) -> Result<Option<usize>> {
    let u_knots = net_joints(k, surface)?;
    // the fork's virtual `GetNaturalUVDomain()`: for a fillet's B-spline surface, its own
    // domain
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let tol = 1.0e-9 * (1.0 + domain.min().x.abs() + domain.max().x.abs());
    for (i, pieces) in kept.iter().enumerate() {
        if pieces.taken || pieces.joined_ends.len() < 2 {
            continue;
        }
        // each corner (the pieces' inner ends) a turn of the surface
        let corners = pieces.joined_ends.len() - 1;
        let same = pieces
            .joined_ends
            .iter()
            .take(corners)
            .all(|&end| u_knots.iter().any(|&knot| (knot - end).abs() <= tol));
        if same {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// The interior u knots of `surface` of multiplicity its u degree or more: where its net is
/// joined, C0 by its parametrization (not the fork's, #22141).
///
/// # Errors
///
/// Those of `GetKnots` and `GetDegree`.
fn net_joints(k: &Kernel, surface: &Surface) -> Result<Vec<f64>> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    let degree = surface.degree_with_nurb(k, SurfParamType::U)?;
    let (knots, multiplicities) = surface.knots_with_nurb(k, SurfParamType::U, None)?;
    let last = knots.len().saturating_sub(1);
    Ok(knots
        .iter()
        .zip(&multiplicities)
        .enumerate()
        .filter(|&(i, (_, &m))| i > 0 && i < last && m >= degree)
        .map(|(_, (&knot, _))| knot)
        .collect())
}

/// `SmFilletSolver::HasBuiltLawCorners` (58d03ef): whether a round of the solver has a
/// law corner that dips or peaks.
#[must_use]
pub fn has_built_law_corners(kept: &[LawCornerPieces]) -> bool {
    kept.iter().any(LawCornerPieces::has_dip_or_peak)
}

/// `sm_SphereZone` (7babe17): the zone of a sphere between two of its circles that cross
/// at the same two points (a law dip's corner ball between its two sides' touch circles),
/// as one rational biquadratic patch kept with its sphere: the ball of centre `centre` and
/// radius `radius` that the four points lie on. u runs from the circle through `on_first`
/// (u = 0) to the one through `on_second` (u = 1), v from `two` (v = 0) to `one` (v = 1);
/// both v ends are poles.
///
/// Inverted about `one`, the sphere is a plane and the circles are lines through the
/// image `Q` of `two`; the zone is the wedge between the rays from `Q` that hold the arcs.
/// The ray turned by a rational quadratic unit vector `d(u)` and run out by
/// `t = v / (1 - v)`, inverted back, is quadratic in each parameter:
///
/// `X - one = k2 (W (Q - one) (1-v)^2 + D v (1-v)) / (W |Q - one|^2 (1-v)^2 + 2 (Q - one).D v (1-v) + W v^2)`
///
/// (`D = W d`, `W` the weight). The wedge must be under a half turn and the middle weights
/// positive; the zone is refused otherwise.
///
/// # Errors
///
/// `SM_ERR` where a point is not finite (an invalid-input cause), `one` and `two` coincide,
/// an arc point is at either pole (it inverts onto `Q`, or it is `one` and has no image),
/// the wedge is a half turn or more, or a weight is not positive; those of
/// `CreateCanonical` and [`BallPatch::create`] (a centre not finite or a radius not
/// positive).
pub fn sphere_zone(
    centre: Point3,
    radius: f64,
    one: Point3,
    two: Point3,
    on_first: Point3,
    on_second: Point3,
) -> Result<BallPatch> {
    let k2 = (two - one).dot(two - one);
    // A NaN passes every `<=` refusal below and builds a NaN net, so a point that is not
    // finite is refused here. `k2` finite means `one` and `two` are.
    if !(k2.is_finite() && on_first.is_finite() && on_second.is_finite()) {
        return Err(SolidError::blend_trace(
            OP_ZONE,
            TraceFailure::ZonePointNotFinite,
        ));
    }
    if k2 <= EFF_ZERO {
        return Err(SolidError::blend_trace(
            OP_ZONE,
            TraceFailure::ZoneEndsCoincide {
                distance: k2.sqrt(),
            },
        ));
    }
    // `None` for a point at `one`, the pole of the inversion: `|x - one|` is 0 (or so
    // small that `k2` over its square overflows) and the point has no image.
    let invert = |x: Point3| {
        let d = x - one;
        let image = one + d * (k2 / d.dot(d));
        image.is_finite().then_some(image)
    };
    let foot_at_pole = || SolidError::blend_trace(OP_ZONE, TraceFailure::ZoneFootAtPole);
    // `two` is more than the effective zero from `one`, so its image is finite
    let q = invert(two).ok_or_else(foot_at_pole)?;
    let mut first = invert(on_first).ok_or_else(foot_at_pole)? - q;
    let mut second = invert(on_second).ok_or_else(foot_at_pole)? - q;
    if first.length() <= EFF_ZERO || second.length() <= EFF_ZERO {
        return Err(SolidError::blend_trace(
            OP_ZONE,
            TraceFailure::ZoneFootAtPole,
        ));
    }
    first = first / first.length();
    second = second / second.length();
    let cos = first.dot(second);
    // The middle control point below divides by 1 + cos, which carries an absolute
    // rounding error of a few ulps from the unit vectors, so its relative error is about
    // eps / (1 + cos). At EFF_ZERO that would be about 1e-4, a net visibly off its
    // sphere; the fork's EFF_ZERO_SQRT keeps it near 1e-10, and the middle weight
    // sqrt((1 + cos) / 2) at least 7e-4. It refuses wedges within about 1.4e-3 rad
    // (sqrt(2e-6)) of a half turn.
    if cos <= -1.0 + EFF_ZERO_SQRT {
        return Err(SolidError::blend_trace(
            OP_ZONE,
            TraceFailure::ZoneWedgeNearHalfTurn { cos },
        ));
    }
    // the unit vector's rational quadratic arc: its control points and weights
    let d = [first, (first + second) / (1.0 + cos), second];
    let w = [1.0, (0.5 * (1.0 + cos)).sqrt(), 1.0];
    let qo = q - one;
    // each row's weights, with `t` run `per` times faster
    let rows = |per: f64| {
        let rows = d.iter().zip(&w).map(move |(&di, &wi)| {
            let dh = di * wi;
            [wi * qo.dot(qo) / (per * per), qo.dot(dh) / per, wi]
        });
        rows.zip(d.iter().zip(&w))
    };
    // Not the fork's (#24765): the weights of a row go as the square, the first power and the
    // zeroth power of the distance between the poles, so a ball of more than about 7 mm (or
    // less than about 0.02 mm) has one a B-spline surface does not take. Running `t` as many
    // times faster as the poles are far apart leaves only the angles in them. It moves no
    // point of the net, so the zone is the same surface. Only where it is needed: the other
    // zones keep the fork's net to the bit.
    let taken = |weight: &f64| (WEIGHT_MIN..=WEIGHT_MAX).contains(weight);
    let per = if rows(1.0).all(|(row, _)| row.iter().all(taken)) {
        1.0
    } else {
        qo.length()
    };
    let mut points = Vec::with_capacity(9);
    let mut weights = Vec::with_capacity(9);
    for (den, (&di, &wi)) in rows(per) {
        let num = [qo * (wi / (per * per)), di * wi * (0.5 / per), Vec3::ZERO];
        for (&den_j, &num_j) in den.iter().zip(&num) {
            if den_j <= EFF_ZERO {
                return Err(SolidError::blend_trace(
                    OP_ZONE,
                    TraceFailure::ZoneWeightNotPositive { weight: den_j },
                ));
            }
            points.push(one + num_j * (k2 / den_j));
            weights.push(den_j);
        }
    }
    let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 2,
        v_degree: 2,
        control_points: &points,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &[3, 3],
        v_multiplicities: &[3, 3],
        u_knots: &[0.0, 1.0],
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&weights),
        uv_domain: None,
    })?;
    BallPatch::create(&net, centre, radius)
}

/// `sm_CurveBetween` (7babe17): a copy of `curve` running from `from` to `to` (reversed
/// if it runs the other way), trimming a longer crossing to those points.
/// Returns `None` when either point is off the curve by more than `tol`, and for a closed
/// curve unless the points are one, at its start ([`arc_between`] for two points). Under
/// [`with_traced_crossings_only`] a longer crossing is not trimmed: it is `None`, and counted.
///
/// # Errors
///
/// Those of `EvaluatePoint`, `Copy` and `ReverseParameterization`.
pub fn curve_between(
    k: &Kernel,
    curve: &Curve,
    from: Point3,
    to: Point3,
    tol: f64,
) -> Result<Option<Curve>> {
    let ivl = curve.natural_interval();
    let start = curve.evaluate_point(k, ivl.min())?;
    let end = curve.evaluate_point(k, ivl.max())?;
    let forward = start.closer_than(tol, from) && end.closer_than(tol, to);
    let backward = start.closer_than(tol, to) && end.closer_than(tol, from);
    let mut copy = curve.copy(k)?;
    let reverse = if forward || backward {
        !forward
    } else if start.closer_than(tol, end) {
        // a closed crossing runs between the points both ways round: `arc_between` says which
        return Ok(None);
    } else if traced_crossings_only() {
        note_left_to_wider_search();
        return Ok(None);
    } else {
        // SSI ends at the pieces' domain boundaries, which need not be the
        // topological rail points. Invert those points on the crossing itself;
        // never replace the crossing by a chord or move a rail to fit it.
        let (Some(a), Some(b)) = (
            parameter_on(k, curve, from, tol)?,
            parameter_on(k, curve, to, tol)?,
        ) else {
            return Ok(None);
        };
        if a == b {
            return Ok(None);
        }
        let mut part = Extent1d::from_min_max(a.min(b), a.max(b));
        copy.trim(k, &mut part, TrimMode::Notify)?;
        b < a
    };
    running(k, copy, reverse, from, to, tol)
}

/// The arc of the closed curve `closed` from `from` to `to` that is the corner's: of the
/// two, the one whose middle is nearer the corner ball's sphere. A peak's sides cross
/// beside the ball between the rail points; the other way round leads away from it.
/// The arc over the curve's own start is joined there into one curve.
///
/// Returns `None` for a curve that is not closed, for rail points within `tol` of each
/// other or farther than `tol` from the curve, and where the two middles' distances from
/// the sphere differ by no more than `2 * tol`: each middle is known within `tol`, so
/// such a difference does not order them.
///
/// # Errors
///
/// Those of the evaluations, the point solves, `Copy`, `Trim`, `JoinWith` and
/// `ReverseParameterization`.
pub fn arc_between(
    k: &Kernel,
    closed: &Curve,
    from: Point3,
    to: Point3,
    corner: &LawCorner,
    tol: f64,
) -> Result<Option<Curve>> {
    let ivl = closed.natural_interval();
    let seam = closed.evaluate_point(k, ivl.min())?;
    if !seam.closer_than(tol, closed.evaluate_point(k, ivl.max())?) || from.closer_than(tol, to) {
        return Ok(None);
    }
    let (Some(a), Some(b)) = (
        parameter_on(k, closed, from, tol)?,
        parameter_on(k, closed, to, tol)?,
    ) else {
        return Ok(None);
    };
    if a == b {
        return Ok(None);
    }
    let (lo, hi) = (a.min(b), a.max(b));

    // each arc's middle: between the two parameters, and half the rest of the way past `hi`
    let mut beyond = hi + 0.5 * (ivl.length() - (hi - lo));
    if beyond > ivl.max() {
        beyond -= ivl.length();
    }
    let gap = |t: f64| -> Result<f64> {
        let p = closed.evaluate_point(k, t)?;
        Ok(((p - corner.centre).length() - corner.radius).abs())
    };
    let (direct, wrapped) = (gap(0.5 * (lo + hi))?, gap(beyond)?);
    let over_seam = if wrapped - direct > 2.0 * tol {
        false
    } else if direct - wrapped > 2.0 * tol {
        true
    } else {
        return Ok(None);
    };

    let piece = |start: f64, end: f64| -> Result<Curve> {
        let mut out = closed.copy(k)?;
        let mut part = Extent1d::from_min_max(start, end);
        out.trim(k, &mut part, TrimMode::Notify)?;
        Ok(out)
    };
    let arc = if over_seam {
        // a rail point at the curve's start leaves nothing to join on that side of it
        let at_seam =
            |t: f64| -> Result<bool> { Ok(closed.evaluate_point(k, t)?.closer_than(tol, seam)) };
        match (at_seam(hi)?, at_seam(lo)?) {
            (false, false) => {
                let mut upper = piece(hi, ivl.max())?;
                let mut lower = piece(ivl.min(), lo)?;
                join_with_gap(k, &mut upper, true, &mut lower, false, Some(tol))?;
                upper
            }
            (false, true) => piece(hi, ivl.max())?,
            (true, false) => piece(ivl.min(), lo)?,
            (true, true) => return Ok(None),
        }
    } else {
        piece(lo, hi)?
    };
    // the direct arc runs from `lo` to `hi`, the one over the start from `hi` to `lo`
    running(k, arc, over_seam != (b < a), from, to, tol)
}

/// The parameter of `point` on `curve`, `None` where it is farther than `tol` from it.
fn parameter_on(k: &Kernel, curve: &Curve, point: Point3, tol: f64) -> Result<Option<f64>> {
    let solutions = curve.global_point_solve(
        k,
        &curve.natural_interval(),
        SolverOperation::Minimize,
        point,
        tol,
        SolutionRequested::Single,
        &GlobalPointSolveOptions::<NoObject>::default(),
    )?;
    let Some(solution) = solutions.as_slice().first() else {
        return Ok(None);
    };
    let t = solution.start.param(0)?;
    Ok(curve
        .evaluate_point(k, t)?
        .closer_than(tol, point)
        .then_some(t))
}

/// `curve`, reversed where `reverse`, if it then runs from `from` to `to` within `tol`.
fn running(
    k: &Kernel,
    mut curve: Curve,
    reverse: bool,
    from: Point3,
    to: Point3,
    tol: f64,
) -> Result<Option<Curve>> {
    if reverse {
        let natural = curve.natural_interval();
        curve.reverse_parameterization(k, &natural)?;
    }
    // trimming can move a parameter onto a knot beside it
    let natural = curve.natural_interval();
    let start = curve.evaluate_point(k, natural.min())?;
    let end = curve.evaluate_point(k, natural.max())?;
    Ok((start.closer_than(tol, from) && end.closer_than(tol, to)).then_some(curve))
}

// solidcore keeps its state in the `Kernel` (solidcore/AGENTS.md). These cross a retry that
// solidcore-ops makes as a second call, which may run on another kernel, so they are kept per
// thread, as `fillet_standard_solver::touch_circle` keeps its own for the same kind of retry. Only
// `with_corners_after_the_trim` and `with_traced_crossings_only` set the switches, and they put them
// back on return and on a panic; the counts only grow and are read as differences.
std::thread_local! {
    /// [`with_corners_after_the_trim`] is running on this thread.
    static AFTER_THE_TRIM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many times this thread built rounds at their corners before a trim
    /// ([`rounds_built_before_the_trim`]).
    static BEFORE_THE_TRIM: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// [`with_traced_crossings_only`] is running on this thread.
    static TRACED_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many corners this thread refused, or took at another edge, for that switch
    /// ([`corners_left_to_wider_search`]).
    static LEFT_TO_WIDER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times this thread has built rounds past their faces exactly at their law's corners
/// before the trim at the creases: a count that only grows. A caller whose blend failed with the
/// count moved may try it again with the corners built after the trim
/// ([`with_corners_after_the_trim`]).
#[must_use]
pub fn rounds_built_before_the_trim() -> u64 {
    BEFORE_THE_TRIM.with(std::cell::Cell::get)
}

/// Count one such build ([`rounds_built_before_the_trim`]).
pub(crate) fn note_built_before_the_trim() {
    BEFORE_THE_TRIM.with(|c| c.set(c.get().wrapping_add(1)));
}

/// `f`, with the rounds past their faces it makes on this thread trimmed at their creases first
/// and built at their law's corners after, as the rounds on their faces are, and as all were
/// before tangency-labs/solidcraft#38014.
pub fn with_corners_after_the_trim<T>(f: impl FnOnce() -> T) -> T {
    /// Puts the setting before back when dropped: on return and on a panic out of `f` alike.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            AFTER_THE_TRIM.with(|c| c.set(before));
        }
    }
    let _restore = Restore(AFTER_THE_TRIM.with(|c| c.replace(true)));
    f()
}

/// Whether [`with_corners_after_the_trim`] is running on this thread.
pub(crate) fn corners_after_the_trim() -> bool {
    AFTER_THE_TRIM.with(std::cell::Cell::get)
}

/// How many law corners this thread has left to the wider search under
/// [`with_traced_crossings_only`]: a count that only grows. A caller whose blend failed there with
/// the count moved may try it again without the switch.
#[must_use]
pub fn corners_left_to_wider_search() -> u64 {
    LEFT_TO_WIDER.with(std::cell::Cell::get)
}

/// Count one such corner ([`corners_left_to_wider_search`]).
pub(crate) fn note_left_to_wider_search() {
    LEFT_TO_WIDER.with(|c| c.set(c.get().wrapping_add(1)));
}

/// `f`, with the peaks of its rounds' laws on this thread built only where a traced crossing of
/// the sides starts and ends at the rail points of the first edge they share, as all were before
/// tangency-labs/solidcraft#36858: no longer crossing trimmed to them, no arc of a closed one, no
/// end section for one that is not traced, and no other shared edge.
pub fn with_traced_crossings_only<T>(f: impl FnOnce() -> T) -> T {
    /// Puts the setting before back when dropped: on return and on a panic out of `f` alike.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            TRACED_ONLY.with(|c| c.set(before));
        }
    }
    let _restore = Restore(TRACED_ONLY.with(|c| c.replace(true)));
    f()
}

/// Whether [`with_traced_crossings_only`] is running on this thread.
pub(crate) fn traced_crossings_only() -> bool {
    TRACED_ONLY.with(std::cell::Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    /// #13790: a sphere zone whose two centers coincide is refused with a typed blend
    /// failure that keeps the `SM_ERR` status of the bare `Upstream` it replaced.
    #[test]
    fn a_zone_with_coincident_centers_is_a_typed_failure() {
        let p = Point3::new(1.0, 0.0, 0.0);
        let error = sphere_zone(Point3::ZERO, 1.0, p, p, p, p).unwrap_err();
        assert_eq!(
            error,
            SolidError::blend_trace(OP_ZONE, TraceFailure::ZoneEndsCoincide { distance: 0.0 })
        );
        assert_eq!(error.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!(error.upstream_status(), Some(crate::error::SM_ERR));
    }

    /// #24765: a zone is the corner ball's sphere between its two circles at any size. Its
    /// weights went as the square of the distance between its poles, so past 10 mm between them
    /// (a ball of about 7 mm on a square edge) or under 0.03 mm a B-spline surface did not
    /// take them. The same corner at sizes either side of both limits: every point of the
    /// surface is on the ball, and u turns from one circle to the other as it does at size 1.
    #[test]
    fn a_zone_is_made_at_any_size() {
        // the middles of the two touch circles, `turn` radians either side of the plane that
        // halves the edge x of the box corner y = z = 20, on the ball of 2 about (0, 18, 18)
        let turn = 0.082_f64;
        let across = 2.0 * det::cos(turn) * 0.5_f64.sqrt();
        let at = |x: f64| Vec3::new(x, across, across);
        let centre = Vec3::new(0.0, 18.0, 18.0);
        let (one, two) = (Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 2.0, 0.0));
        let (first, second) = (at(-2.0 * det::sin(turn)), at(2.0 * det::sin(turn)));
        let k = Kernel::default();
        let zone = |size: f64| {
            let on = |p: Vec3| Point3::ZERO + (centre + p) * size;
            let c = Point3::ZERO + centre * size;
            let zone = sphere_zone(c, 2.0 * size, on(one), on(two), on(first), on(second));
            (c, Surface::from(zone.unwrap()))
        };
        let (_, unit) = zone(1.0);
        for size in [1e-3, 0.01, 1.0, 3.5, 3.6, 28.0, 1e3] {
            let (c, zone) = zone(size);
            for (u, v) in [(0.0, 0.5), (0.3, 0.2), (0.5, 0.5), (0.8, 0.9), (1.0, 0.4)] {
                let p = zone.evaluate_point(&k, Point2::new(u, v)).unwrap();
                let off = (p - c).length() - 2.0 * size;
                assert!(
                    off.abs() <= 1e-12 * size.max(1.0) * 20.0,
                    "{size} {u} {v}: {off}"
                );
            }
            // u is the turn from one circle to the other at any size
            for u in [0.0, 0.3, 1.0] {
                let normal = |s: &Surface, size: f64| {
                    let p = s.evaluate_point(&k, Point2::new(u, 0.5)).unwrap();
                    let d = (p - Point3::ZERO) / size - centre - one;
                    let n = d.cross(two - one);
                    n / n.length()
                };
                let apart = (normal(&zone, size) - normal(&unit, 1.0)).length();
                assert!(apart < 1e-9, "{size} {u}: {apart}");
            }
        }
    }

    /// #35660: a foot at either pole of the zone is refused with `ZoneFootAtPole`. A foot
    /// at `one`, the pole of the inversion, has no image: its inversion divided by zero and
    /// the NaN passed every `<=` refusal, failing later as a bad net. A point that is not
    /// finite is refused with `ZonePointNotFinite`, of the invalid-input class, before any
    /// refusal it would slip past.
    #[test]
    fn a_zone_refuses_a_foot_at_either_pole_and_points_not_finite() {
        // the dip corner of `solidcore/tests/wr685_law_corners.rs`, whose zone builds: the
        // ball's centre, its two rail points and the middles of the two touch arcs
        let centre = Point3::new(10.0, 18.0, 18.0);
        let (one, two) = (Point3::new(10.0, 18.0, 20.0), Point3::new(10.0, 20.0, 18.0));
        let first = Point3::new(
            9.836_214_625_857_186,
            19.409_463_435_357_033,
            19.409_463_435_357_033,
        );
        let second = Point3::new(
            10.163_785_374_142_813,
            19.409_463_435_357_033,
            19.409_463_435_357_033,
        );
        let zone = |on_first, on_second| sphere_zone(centre, 2.0, one, two, on_first, on_second);
        assert!(zone(first, second).is_ok());

        let foot_at_pole = SolidError::blend_trace(OP_ZONE, TraceFailure::ZoneFootAtPole);
        for (on_first, on_second) in [(one, second), (first, one), (two, second), (first, two)] {
            assert_eq!(
                zone(on_first, on_second).unwrap_err(),
                foot_at_pole,
                "{on_first:?} {on_second:?}"
            );
        }

        let nan = Point3::new(f64::NAN, 0.0, 0.0);
        let not_finite = SolidError::blend_trace(OP_ZONE, TraceFailure::ZonePointNotFinite);
        assert_eq!(not_finite.kind(), crate::error::ErrorKind::InvalidInput);
        for points in [
            [nan, two, first, second],
            [one, nan, first, second],
            [one, two, nan, second],
            [one, two, first, nan],
            [Point3::new(f64::INFINITY, 0.0, 0.0), two, first, second],
        ] {
            let [one, two, on_first, on_second] = points;
            assert_eq!(
                sphere_zone(centre, 2.0, one, two, on_first, on_second).unwrap_err(),
                not_finite,
                "{points:?}"
            );
        }
    }
}
