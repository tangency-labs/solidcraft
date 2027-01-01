//! Which constant rounds are exact (opt-in, not upstream): a blend's faces as the natural
//! quadrics they lie on, the one classification of the curve the rolling ball's centre runs
//! on (the spine) from their kinds and placement, and the dispatch of a classified round to
//! its exact builder.
//!
//! Not in the pinned upstream: the SolidCraft fork's `source/SMLib/src/SmFilletExact.cpp`
//! and `source/SMLib/inc/SmFilletExact.h` (tangency-labs/smlib@b5f2867, in its final form at
//! tangency-labs/smlib@7ac037e), behind
//! [`UpstreamFixes::fillet_exact_round_classes`](crate::kernel::UpstreamFixes::fillet_exact_round_classes)
//! (WR-669).
//!
//! | Rust                               | Fork                                       |
//! |------------------------------------|--------------------------------------------|
//! | [`QuadricKind`]                    | `SmBlendQuadric::Kind`                     |
//! | [`BlendQuadric`]                   | `SmBlendQuadric`                           |
//! | [`BlendQuadric::from_surface`]     | `SmBlendQuadric::FromSurface`              |
//! | `quadric_of_surface` (private)     | `sm_QuadricOfSurface`                      |
//! | [`BlendQuadric::offset`]           | `SmBlendQuadric::Offset`                   |
//! | [`BlendQuadric::normal`]           | `SmBlendQuadric::Normal`                   |
//! | [`BlendQuadric::distance`]         | `SmBlendQuadric::Distance`                 |
//! | [`BlendQuadric::implicit`]         | `SmBlendQuadric::Implicit`                 |
//! | [`BlendQuadric::is_revolved`]      | `SmBlendQuadric::IsRevolved`               |
//! | [`BlendSpine`]                     | `SmBlendSpine`                             |
//! | [`ExactBlend`]                     | `SmExactBlend`                             |
//! | [`classify_blend_spine`]           | `sm_ClassifyBlendSpine`                    |
//! | `line_spine` (private), [`BlendQuadric::foot`] | none (#2405): the line spine's line and the faces' feet of it |
//! | [`classify_exact_blend`]           | `SmFilletSolver::ClassifyExactBlend`       |
//! | [`calc_exact_fillet_geom`]         | `SmFilletSolver::CalcExactFilletGeom`      |
//! | [`ball_zone_open_at_an_end`], [`CollapsedOffset`] | not the fork's (#2401): a collapsed offset's zone open at an end |
//! | `bending_toward_ball`, `focal_offset`, `edge_match`, `EdgeMatch` (private) | none (solidcore #2652) |
//! | `across`, `lines_meet`, `coaxial`, `inscribed_radius`, `pair_plane`, `points_with_contact`, `directions_with_dots`, `touching_point` (private) | `sm_Across`, `sm_LinesMeet`, `sm_Coaxial`, `sm_InscribedRadius`, `sm_PairPlane`, `sm_PointsWithContact`, `sm_DirectionsWithDots`, `sm_TouchingPoint` |
//! | [`classify_ball_on_collapsed_offset`], `curve_crosses_quadric` (private) | none (solidcore #2403) |
//! | `curves_cross` (private) | none (solidcore #3650): two collapsed offsets crossing |
//! | `ball_on_face_along_arc` (private) | none (solidcore #2652) |
//! | [`ball_past_an_end`], [`PastAnEnd`], `ball_on_line`, `past_end` (private) | not the fork's (#14846): a round with no section between its edge's ends, certified over the face it rolls on |
//!
//! Failures (#15034): absent caller-supplied solver slots, topology and geometry report
//! [`BlendFailure::InputMissing`]; a support's quadric that misses its point or normal
//! reports [`BlendFailure::QuadricReadbackMismatch`] with the measurements. The exact
//! build succeeding without storing its fillet surface is a [`BlendFailure::Defect`],
//! because that build just stored one. Three repeated support lookups are deleted: the
//! classification and ball-zone loops keep their slot across its offset's extension,
//! and the ball-zone end loop uses the base surface saved with its focal offset.
//!
//! Deviations:
//! - **A round of the ball's radius as a face (solidcore #2403, not in the fork).** A
//!   torus is read too ([`QuadricKind::Torus`]), so that one moved in by its tube
//!   radius is its tube-centre circle
//!   ([`QuadricKind::Circle`]), as a cylinder so moved is its axis. An offset collapsed
//!   onto such a curve that the other offset crosses is a point spine
//!   ([`classify_ball_on_collapsed_offset`]): the round along an earlier round's end curve,
//!   where that round has the ball's radius, is a piece of the ball.
//! - **Coaxial torus supports (#19182).** A torus shares the circular-spine
//!   construction of the other surfaces of revolution: intersect its circular meridian
//!   with the other offset's meridian, then revolve the ball's exact section. Noncoaxial
//!   tori stay traced; a torus collapsed onto its centre circle keeps its point-spine rule.
//! - **An offset collapsed by its geometry (solidcore #2652, not in the fork).** With
//!   a constant ball, a round on a face of no natural quadric (a
//!   B-spline, as a round of the ball's radius built by a trace) and a surface quadric is
//!   the ball's piece ([`BlendSpine::Point`]) where the geometry says the face is as wide as
//!   the ball: the ball's centre is the same at every point of the round and the ball lies
//!   on the face along its contact arc, within the solver's tolerance
//!   (`ball_on_face_along_arc`, decided where it is built); otherwise it is traced. Where
//!   the edge's points find the zone open, the face is read again where the ball touches it
//!   (solidcraft #23594): its radius at the edge itself is not where the ball rolls, and the
//!   round takes that strip away.
//! - **Out-params.** `FromSurface`, `ClassifyExactBlend` and `CalcExactFilletGeom` return
//!   their results (`rQuadric`, `rBlend`, `rbBuilt`); `Implicit` returns `(A, b, c)`.
//! - **Rational classes.** The conic, conic-pair and nodal-quartic classes are built
//!   exactly by [`spine_geom::calc_rational_spine_fillet_geom`] (tangency-labs/smlib@0061c41,
//!   1b5f1e7, dda3b5d); a nodal-quartic round whose trace ends at the node stays traced,
//!   as the fork's.
//! - **A chamfer round a circle** (a linear section, class circle) is traced unless
//!   `fillet_chamfer_cone_on_arc` (WR-421) is on as well: the fork revolves it
//!   unconditionally; here that revolution stays behind its own flag.
//! - **A point spine with a noncircular section (#2905).** The spherical builders
//!   require a circular section; other sections stay with their own traced generator.
//! - **Recognisers' statuses.** `SmSphere::IsNurbSurfaceSphere` returning `TRUE` without a
//!   sphere (its `SER`s) is "no sphere", as the fork's `&& pNurbSphere != NULL` reads it:
//!   [`Sphere::is_nurb_surface_sphere`]'s non-`Unported` errors.
//! - **The line spine's line (not the fork, #2405).** [`classify_blend_spine`] also gives a
//!   line spine its line, `O1 ∩ O2` in closed form (`line_spine`): two planes meet along
//!   `n1 x n2`, a plane parallel to a cylinder's axis and two cylinders with parallel axes
//!   along the axis through their sections' crossing nearest the classified centre. The
//!   line class's cylinder is built on it, its rails on the faces' feet of it
//!   ([`BlendQuadric::foot`]), where the fork takes the solved stations' centres and feet
//!   (2e-12 off the spine on the fork's oblique Ball).
//! - No recursion: `FromSurface` of an offset surface reads its base once, and a base that
//!   is itself an offset surface is read once more and no further (the solver's offset
//!   surfaces are at most two levels deep, as `CalcFilletGeom`'s cast of the base assumes);
//!   a deeper one is a surface of no kind.

use crate::blend::fillet_exact::class::{
    across, classify_faces, coaxial, coaxial_reach, curve_crosses_quadric, curves_cross,
    inscribed_radius, lines_meet, meet, pair_plane_form, point_and_normal, OP,
};
pub use crate::blend::fillet_exact::class::{
    arc_section_implicit, chord_implicit, circle_chord_feet, circle_chord_implicit,
    circle_chord_wedge, circle_spine_meridian, class_surface, classify_ball_on_collapsed_offset,
    classify_blend_spine, classify_supports, BlendQuadric, BlendSpine, ClassInputs, ExactBlend,
    QuadricKind,
};
use crate::blend::fillet_geom::p1::{FilletBrep, FilletGeomId};
use crate::blend::fillet_solver::p1::{FilletSolver, FilletSolverOps, FilletSurfaceGeneratorType};
use crate::error::blend::{BlendFailure, BlendInput};
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::vector2d::Point2;
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::knots::Side;
use crate::surface::procedural_blend::exact::{ExactClass, ExactRound};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{Brep, EdgeId, FaceId};

pub use solidcore_kernel::blend::fillet_exact::class;
mod past_end;
pub use solidcore_kernel::blend::fillet_exact::rational;
mod spine_geom;

/// Not the fork (solidcore #2652): a face's bending toward the ball at `uv`, read from its
/// geometry: the point, the unit normal toward the ball (the side `off`, the ball centre's
/// signed offset along the face's normal, is on), the principal curvatures toward the ball
/// (larger first: the roots of `(L - kE)(N - kG) - (M - kF)^2`) and the unit principal
/// direction of the larger. `None` at a pole (`Su x Sv = 0`) or where that direction is not
/// defined (an umbilic).
///
/// # Errors
///
/// Those of the evaluation.
fn bending_toward_ball(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    off: f64,
) -> Result<Option<Bending>> {
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: false,
    };
    let d = surface.evaluate(k, uv, 2, 2, flags)?;
    let at = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
    let (Some(s), Some(sv), Some(svv), Some(su), Some(suv), Some(suu)) =
        (at(0, 0), at(0, 1), at(0, 2), at(1, 0), at(1, 1), at(2, 0))
    else {
        return Ok(None);
    };
    let m = su.cross(sv);
    let dl = m.length();
    // (a NaN length is a pole too) (T-7758) so is a point where one partial vanishes against
    // the other, as on a boundary that collapses to a point (the end of a chamfer that pinches
    // out where its faces meet tangentially): there `|Su x Sv|` is about `|Su| |Sv|` however
    // small `Sv` is, so the test against their product alone misses it, and the curvatures
    // read from the rounding noise of `Sv` (about 1e14 here) name a face far narrower than the
    // ball
    let (lu, lv) = (su.length(), sv.length());
    let scale = lu.max(lv);
    if dl.is_nan() || dl <= EFF_ZERO * lu * lv || dl <= EFF_ZERO * scale * scale || dl <= 0.0 {
        return Ok(None);
    }
    let n = m * ((if off < 0.0 { -1.0 } else { 1.0 }) / dl);
    let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let (l, mm, nn) = (suu.dot(n), suv.dot(n), svv.dot(n));
    let a = l * nn - mm * mm;
    let b = e * nn + g * l - 2.0 * f * mm;
    let c = e * g - f * f;
    let disc = b * b - 4.0 * a * c;
    let root = (if disc > 0.0 { disc } else { 0.0 }).sqrt();
    let (k_max, k_min) = ((b + root) / (2.0 * c), (b - root) / (2.0 * c));
    // the principal direction of k_max, from the larger row of II - k I
    let r0 = (l - k_max * e, mm - k_max * f);
    let r1 = (mm - k_max * f, nn - k_max * g);
    let (p, q) = if r0.0.abs() + r0.1.abs() >= r1.0.abs() + r1.1.abs() {
        r0
    } else {
        r1
    };
    let Ok(bending) = (su * (-q) + sv * p).unitize() else {
        return Ok(None);
    };
    Ok(Some(Bending {
        point: s,
        normal: n,
        k_max,
        k_min,
        direction: bending,
    }))
}

/// [`bending_toward_ball`]'s answer.
#[derive(Debug, Clone, Copy)]
struct Bending {
    point: Point3,
    /// The unit normal toward the ball.
    normal: Vec3,
    /// The larger principal curvature toward the ball.
    k_max: f64,
    /// The smaller.
    k_min: f64,
    /// The unit principal direction of `k_max`.
    direction: Vec3,
}

/// Not the fork (solidcore #2652): the offset by the ball (`off`) of a face of no natural
/// quadric at `uv` where its larger radius of curvature toward the ball is the ball's
/// (within `tol`): its focal curve's tangent line through the ball's centre there
/// ([`QuadricKind::Line`], along the face's other principal direction), or the centre
/// ([`QuadricKind::Point`]) where both are. `None` where the offset does not collapse
/// there.
///
/// # Errors
///
/// Those of the evaluation.
fn focal_offset(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    off: f64,
    tol: f64,
) -> Result<Option<BlendQuadric>> {
    let Some(Bending {
        point: s,
        normal: n,
        k_max,
        k_min,
        direction: bending,
    }) = bending_toward_ball(k, surface, uv, off)?
    else {
        return Ok(None);
    };
    let radius = off.abs();
    if k_max.is_nan() || k_max <= 0.0 || (1.0 / k_max - radius).abs() > tol {
        return Ok(None);
    }
    let centre = s + n * radius;
    if k_min > 0.0 && (1.0 / k_min - radius).abs() <= tol {
        return Ok(Some(BlendQuadric {
            kind: QuadricKind::Point,
            point: centre,
            ..BlendQuadric::default()
        }));
    }
    let Ok(dir) = n.cross(bending).unitize() else {
        return Ok(None);
    };
    Ok(Some(BlendQuadric {
        kind: QuadricKind::Line,
        point: centre,
        dir,
        ..BlendQuadric::default()
    }))
}

/// Not the fork (solidcore #2652): how a face of no natural quadric matches a ball of
/// radius `|off|` along an edge (`curve` over `ivl`, on the face): [`EdgeMatch::Full`] where
/// its larger radius of curvature toward the ball is the ball's (within `tol`) at each of
/// [`EDGE_STATIONS`]` + 1` stations, [`EdgeMatch::Partial`] with its least radius there where
/// that holds at some stations only or the radius crosses the ball's between two,
/// [`EdgeMatch::None`] otherwise (or where a station does not drop onto the face).
///
/// Not the fork (solidcraft #23594): given `contacts` (the caller solves them where the
/// edge's points find the zone open), a station is read where the ball touches the face, its
/// section's contact on the face (the face's `face`-th, at the station's index), as Lukács's
/// enclosure check reads it (`docs/generic-blend.md` §3.3). The face's radius on the edge
/// itself is not where the ball rolls: a face that bends tighter than the ball just at the
/// edge (a wave's crest), on the strip the round takes away, has no offset collapsing under
/// the ball. A station without a section (a face as wide as the ball, whose offset
/// collapses, has none: #16768's `BallCheck::Collapsed`), or whose bending does not read at
/// the contact, is read at the edge's point, as before.
///
/// # Errors
///
/// Those of the evaluations and the drops.
fn edge_match(
    k: &Kernel,
    surface: &Surface,
    curve: &crate::curve::curve::Curve,
    ivl: crate::geom::extent1d::Extent1d,
    off: f64,
    tol: f64,
    contacts: &[Option<[Point2; 2]>],
    face: usize,
) -> Result<EdgeMatch> {
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    const STATIONS: u32 = EDGE_STATIONS;
    let radius = off.abs();
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let (mut all, mut some, mut crosses) = (true, false, false);
    let mut side = 0.0_f64;
    let mut least = BIG_DOUBLE;
    for i in 0..=STATIONS {
        let v = curve.evaluate_point(k, ivl.evaluate(f64::from(i) / f64::from(STATIONS)))?;
        let dropped =
            surface.drop_point::<NoObject>(k, v, &domain, &DropPointOptions::default())?;
        if !dropped.success {
            return Ok(EdgeMatch::None);
        }
        // (solidcraft #23594) where the ball touches the face, else (no section there, or no
        // bending read at the contact) the edge's point
        let at_contact = match contact_uv(contacts, i as usize, face) {
            Some(uv) => bending_toward_ball(k, surface, uv, off)?,
            None => None,
        };
        let bending = match at_contact {
            Some(b) => Some(b),
            None => bending_toward_ball(k, surface, dropped.result_uv, off)?,
        };
        let rho = match bending {
            Some(b) if b.k_max > 0.0 => 1.0 / b.k_max,
            _ => BIG_DOUBLE,
        };
        least = least.min(rho);
        if (rho - radius).abs() <= tol {
            some = true;
            continue;
        }
        all = false;
        let here = if rho < radius { -1.0 } else { 1.0 };
        #[allow(clippy::float_cmp)] // the +-1 signs
        if side != 0.0 && here != side {
            crosses = true;
        }
        side = here;
    }
    Ok(if all {
        EdgeMatch::Full
    } else if some || crosses {
        EdgeMatch::Partial(least)
    } else {
        EdgeMatch::None
    })
}

/// The steps of the edge's parameter [`edge_match`] reads a face at (its stations: the ends
/// and the 15 points between, equally spaced), for the ball's contacts the caller solves
/// there.
pub const EDGE_STATIONS: u32 = 16;

/// The ball's contact on face `face` at station `station` of `contacts` (solidcraft #23594),
/// `None` where none was solved there.
fn contact_uv(contacts: &[Option<[Point2; 2]>], station: usize, face: usize) -> Option<Point2> {
    contacts
        .get(station)
        .copied()
        .flatten()
        .and_then(|c| c.get(face).copied())
}

/// The face's collapsed offset at `uv` ([`focal_offset`]) with its bending toward the ball
/// there, `None` where either reads nothing.
///
/// # Errors
///
/// Those of the evaluation.
fn focal_at(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    off: f64,
    tol: f64,
) -> Result<Option<(BlendQuadric, Bending)>> {
    Ok(focal_offset(k, surface, uv, off, tol)?.zip(bending_toward_ball(k, surface, uv, off)?))
}

/// [`edge_match`]'s answer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum EdgeMatch {
    /// The face is as wide as the ball along the whole edge.
    Full,
    /// Along part of it, the face's least radius of curvature toward the ball given.
    Partial(f64),
    /// Nowhere.
    None,
}

/// The conic of a [`BlendSpine::ConicPair`] on which the edge lies (solidcore #2952). The
/// two conics cross where the two faces touch, so a station there lies on both and does not
/// tell them apart: the spine is then read off the edge. The faces meet in their own pair of
/// conics, in planes of the same normals as the offsets' (they depend on the axes alone),
/// and `mid`, the edge's middle, lies on one of those.
fn pair_plane_of_edge(blend: &mut ExactBlend, mid: Point3, tol: f64) {
    let [a, b] = blend.offsets;
    let Some(c) = lines_meet(a.point, a.dir, b.point, b.dir, tol) else {
        return;
    };
    let rho = 0.5 * (inscribed_radius(&a, c) + inscribed_radius(&b, c));
    let [fa, fb] = blend.faces;
    let rho_faces = 0.5 * (inscribed_radius(&fa, c) + inscribed_radius(&fb, c));
    let off = |sign: f64| {
        pair_plane_form(&blend.faces, rho_faces, sign)
            .map_or(BIG_DOUBLE, |(n, k, len)| (n.dot(mid - c) - k).abs() / len)
    };
    let sign = if off(1.0) <= off(-1.0) { 1.0 } else { -1.0 };
    if let Some((n, k, len)) = pair_plane_form(&blend.offsets, rho, sign) {
        let normal = n * (1.0 / len);
        blend.point = c + normal * (k / len);
        blend.dir = normal;
    }
}

/// `SmFilletSolver::ClassifyExactBlend(rTsectPnt, rBlend)`: the exact class of the
/// solver's constant round from its faces' kinds and placement at `tsect`. The faces are
/// the offset surfaces' bases; each face's offset there is the ball's radius along its
/// normal, either way. A section other than the circle (or the chamfer's line), a face of
/// no natural quadric, or no surface generator is [`BlendSpine::Traced`]; so is a rational
/// spine other than a line, circle or point for a solver whose offsets may vary along the
/// edge. Placements are decided within the target B-rep's tolerance.
///
/// # Errors
///
/// Those of `CanMakeAnalytic`, `SetupOffsetValues`, the evaluations and
/// [`BlendQuadric::from_surface`]; [`BlendFailure::InputMissing`] for a missing edge use,
/// edge or offset surface (status `SM_ERR_NULL_POINTER`, upstream: `NER`).
pub fn classify_exact_blend(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &Brep,
    tsect: &TsectPnt,
) -> Result<ExactBlend> {
    let blend = ExactBlend::default();
    if !ops.can_make_analytic()? {
        return Ok(blend);
    }
    let Some(fsg) = ops.solver().fsg.as_ref() else {
        return Ok(blend);
    };
    let section = fsg.fillet_surface_generator_type();
    if !matches!(
        section,
        FilletSurfaceGeneratorType::Circular
            | FilletSurfaceGeneratorType::Linear
            | FilletSurfaceGeneratorType::Conic
    ) {
        return Ok(blend);
    }

    // placements are decided within the body's tolerance (the filleted edge's B-rep)
    let eu0 = ops.solver().edgeuse(0)?.ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::InputMissing(BlendInput::SolverEdgeuse { rail: 0 }),
        )
    })?;
    let e = eu::edge(b, eu0)?.ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::InputMissing(BlendInput::EdgeuseEdge { edgeuse: eu0 }),
        )
    })?;
    let tol = b.tolerance();

    let mut radius = 0.0;
    ops.setup_offset_values(tsect, Some(&mut radius))?;
    // Not the fork (solidcore #2652): with a constant ball, a face of no natural quadric is
    // read on (`classify_faces`: the ball's piece where its centre stays put)
    let any_faces = !ops.offset_radii_can_change()?;
    let mut faces = [BlendQuadric::default(); 2];
    let mut uvs = [Point2::new(0.0, 0.0); 2];
    let mut offs = [0.0; 2];
    let mut centre = Point3::ZERO;
    for i in 0..2 {
        let uv = tsect.uv_pos(if i == 0 {
            SrfIndex::First
        } else {
            SrfIndex::Second
        });
        let slot = ops.solver_mut().surface_mut(i)?.ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::InputMissing(BlendInput::SupportSurface { rail: i }),
            )
        })?;
        let face = BlendQuadric::from_surface(k, slot.surface.base_surface(), uv, tol)?;
        if face.kind == QuadricKind::None && !any_faces {
            return Ok(blend);
        }
        let q = slot.surface.surface.evaluate_point_extending(k, uv)?;
        // A station past the face's edge is read where its offset was: on the extension
        // just made, which a base surface does not reach (its point there clamps to the
        // edge, and `q - p` is no offset). Not the fork (SolidCraft #19679): and at the
        // point the offset read, which past a periodic seam (a sphere's or cone's section
        // beside its seam) is `uv` wrapped across it; read at `uv` itself the base clamps
        // to the seam, and `q - p` was the offset only to 1.7e-8 (a 0.22 round 0.0036 of a
        // turn past it): the class built from it put its spine that far off the face's
        // offset, and the section's arc failed.
        let at = slot.surface.surface.evaluated_uv(k, uv)?;
        let base = slot.surface.base_surface();
        let (p, n) = slot
            .surface
            .surface
            .with_extended_base_surface(|ext| point_and_normal(k, ext.unwrap_or(base), at))?;
        if let (Some(f), Some(u), Some(o)) = (faces.get_mut(i), uvs.get_mut(i), offs.get_mut(i)) {
            *f = face;
            *u = uv;
            *o = (q - p).dot(n);
        }
        if i == 0 {
            centre = q;
        }
    }
    let radii_can_change = ops.offset_radii_can_change()?;
    let inputs = ClassInputs {
        uv: uvs,
        offsets: offs,
        centre,
        tol,
        ball_on_collapsed: !radii_can_change,
        radii_can_change,
    };
    let mut blend = classify_faces(faces, &inputs);
    if blend.spine == BlendSpine::ConicPair {
        use crate::topology::edge;
        if let Some(curve) = edge::curve(b, e)? {
            let mid = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
            pair_plane_of_edge(&mut blend, mid, tol);
        }
    }
    Ok(blend)
}

/// Not the fork (#17263): the ball's centre of a circle spine in the half-plane through the
/// axis and `near`: the crossing of the offsets' meridians nearest `near` (as
/// [`class_surface`]'s torus takes it), turned into that half-plane. `None` for a blend
/// that is not a circle spine, `near` on the axis, an offset with no meridian and offsets
/// whose meridians do not cross.
#[must_use]
pub fn circle_spine_station(blend: &ExactBlend, near: Point3) -> Option<Point3> {
    if blend.spine != BlendSpine::Circle {
        return None;
    }
    let (a, d) = (blend.point, blend.dir);
    let w = near - a;
    let radial = across(w, d);
    let radial = radial.unitize().ok()?;
    let spine = circle_spine_meridian(blend, near)?;
    Some(a + d * spine.y + radial * spine.x.abs())
}

/// [`ball_zone_open_at_an_end`]'s refusal: the radius named (the face's) and whether the
/// face is as wide as the ball along part of the edge only (solidcore #2652), not along the
/// whole edge with the zone open at an end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollapsedOffset {
    /// The face's radius of curvature toward the ball: its radius, or (partial) its least
    /// along the edge.
    pub radius: f64,
    /// Whether the face is as wide as the ball along part of the edge only.
    pub partial: bool,
}

/// Classification of a constant ball's collapsed offset zone along an open edge
/// ([`ball_zone_state`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CollapsedBallZone {
    /// No offset collapses in a form this check classifies (or the edge is closed).
    Unclassified,
    /// The collapsed offset's zone is open at an end of the edge, or partial along it.
    Open(CollapsedOffset),
    /// An open edge whose collapsed offset crosses the other surface quadric in one fixed
    /// point and whose zone closes at both ends (`#2403` corner ball).
    ClosedPointBall,
}

/// Not the fork's (#2401, #17379): for a constant ball of
/// `radius` (`None`: the solver's own) whose offset of one of its faces collapses (the face
/// a cylinder, sphere or torus as wide as the ball, the ball inside it: its offset is the axis,
/// the centre or the tube's circle, [`QuadricKind::Line`], [`QuadricKind::Point`] or
/// [`QuadricKind::Circle`]), the radius of that face
/// where the zone the ball sweeps is open at an end of the edge; `None` where no offset
/// collapses, the edge is closed, or each end closes it.
///
/// The ball's centre then lies on the collapsed offset and the other face's offset at once:
/// it does not move along the edge, and every section of the round is a section of that one
/// ball. The zone it sweeps ends at an end of the edge only where the plane through that end
/// square to the edge holds the centre: the next round's section there (the tray's seam, a
/// cornered block's rim) or its End's plane. Otherwise the zone has no section at that end
/// (the ball touches the other face at one point off it, as at the tangent ends of the
/// middle edge of an arc's tangent chain) and no round ends there. Judged where the
/// collapsed axis crosses that plane (or lies in it): the centre is there if that point lies
/// on the other face's offset, within the solver's tolerance.
///
/// Not the fork's (#18190): an end where the edge ends on a side face it crosses (not tangent
/// to it, [`side_faces_crossed`]) is where the round ends in that face. Where the other face's
/// offset is a plane, sphere, cylinder or cone, the ball touches that face at one point, the
/// foot of its fixed centre ([`fixed_centre`]), and every section of the round runs to it.
/// Where that side face holds the touch point, the round's end runs down to it on the other
/// face's edge with the side face: its rail on the other face is that one point on the face's
/// boundary, and it takes the whole of the face there, so the zone is open at that end. A
/// notch's floor rounded at the notch's radius, its edge ending on a curved side through the
/// notch's axis, is that (before, judged by the plane square to the edge, which holds the
/// axis, it was built and the intersection of the round with the side failed). Where the side
/// face misses the touch point the end is judged by the plane square to the edge, as before.
/// So it is where the side is flat and holds the ball's centre too (half a rod's end rounded or
/// chamfered at the rod's radius, its flat side through the axis): that plane is the one square
/// to the edge, it cuts the ball in the blend's own section, and the blend ends on it in that
/// section. A round is judged so only where every edge at that end is convex
/// (`edges_at_end_convex`).
///
/// An end at a vertex of one of `joined` (the session's other blended edges) is where the
/// chain runs on into the next round: the Join places that
/// round's section through the fixed centre and the piece is built as the ball's triangle
/// between the two sections (`classify_ball_on_collapsed_offset`, #2403), so that end
/// closes the zone whatever the plane square to the edge. The caller passes `joined` only
/// under that flag; without it such a piece is traced and is judged by the plane alone.
///
/// Not the fork (solidcore #2652; the rule of hub #2243): a face of no natural quadric (a
/// B-spline) is judged by its geometry along the edge (`edge_match`). As wide as the ball
/// along the whole edge (its larger radius of curvature toward the ball the ball's, within
/// the body's tolerance, at every station), its offset collapses as a cylinder's does, onto
/// its focal curve (`focal_offset`), read again at each end's own foot to judge that end.
/// As wide as the ball along part of the edge only, it is refused
/// ([`CollapsedOffset::partial`]), naming the face's least radius of curvature toward the
/// ball along the edge: open, as below it the ball no longer matches the face anywhere.
/// (solidcraft #23594) Its geometry is read where the ball touches it: `contacts` holds the
/// ball's section's contacts on the two faces at each of the edge's [`EDGE_STATIONS`]` + 1`
/// stations (`None` where no section is found; empty where neither face needs them).
///
/// # Errors
///
/// Those of the drops, the evaluations and the topology lookups; `SM_ERR_NULL_POINTER` for
/// a solver without its edge use, offset surfaces or edge curve.
pub fn ball_zone_open_at_an_end(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &mut Brep,
    radius: Option<f64>,
    joined: &[EdgeId],
    contacts: &[Option<[Point2; 2]>],
) -> Result<Option<CollapsedOffset>> {
    Ok(
        match ball_zone_state(ops, k, b, radius, joined, contacts)? {
            CollapsedBallZone::Open(open) => Some(open),
            CollapsedBallZone::Unclassified | CollapsedBallZone::ClosedPointBall => None,
        },
    )
}

/// Classifies a collapsed-offset edge into open zone, closed point-ball (`#2403`), or
/// unclassified. See [`ball_zone_open_at_an_end`].
///
/// # Errors
///
/// Same as [`ball_zone_open_at_an_end`].
pub fn ball_zone_state(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &mut Brep,
    radius: Option<f64>,
    joined: &[EdgeId],
    contacts: &[Option<[Point2; 2]>],
) -> Result<CollapsedBallZone> {
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    use crate::topology::edge;
    let eu0 = ops.solver().edgeuse(0)?.ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::InputMissing(BlendInput::SolverEdgeuse { rail: 0 }),
        )
    })?;
    let e = eu::edge(b, eu0)?.ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::InputMissing(BlendInput::EdgeuseEdge { edgeuse: eu0 }),
        )
    })?;
    if edge::is_closed(b, e)? {
        return Ok(CollapsedBallZone::Unclassified);
    }
    let curve = edge::evaluation_curve(b, e)?
        .ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::InputMissing(BlendInput::EdgeCurve { edge: e }),
            )
        })?
        .clone();
    let ivl = edge::interval(b, e)?;
    let tol = b.tolerance();
    let approx = ops.solver().approx_tol_3d;
    let chamfer = ops.solver().chamfer.is_some();
    let mid = curve.evaluate_point(k, ivl.evaluate(0.5))?;

    // each face's quadric there and its offset by the ball; (solidcore #2652) a face of no
    // natural quadric as wide as the ball along the whole edge, its offset collapsed by its
    // geometry (`edge_match`, `focal_offset`)
    let mut faces = [BlendQuadric::default(); 2];
    let mut offsets = [BlendQuadric::default(); 2];
    let mut focal = [None, None];
    for i in 0..2 {
        let slot = ops.solver_mut().surface_mut(i)?.ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::InputMissing(BlendInput::SupportSurface { rail: i }),
            )
        })?;
        let (face, n, uv) = {
            let base = slot.surface.base_surface();
            let domain = base.natural_uv_domain_with_nurb(k)?;
            let dropped =
                base.drop_point::<NoObject>(k, mid, &domain, &DropPointOptions::default())?;
            if !dropped.success {
                return Ok(CollapsedBallZone::Unclassified);
            }
            let uv = dropped.result_uv;
            let face = BlendQuadric::from_surface(k, base, uv, tol)?;
            let (_, n) = point_and_normal(k, base, uv)?;
            (face, n, uv)
        };
        let mut off = slot
            .surface
            .surface
            .signed_offset_along_extending(k, uv, n)?;
        if let Some(r) = radius {
            off = if off < 0.0 { -r } else { r };
        }
        let offset = if face.kind == QuadricKind::None {
            let base = slot.surface.base_surface();
            match edge_match(k, base, &curve, ivl, off, tol, contacts, i)? {
                // as wide as the ball along part of the edge only: refused, naming the face's
                // least radius there (hub #2243)
                EdgeMatch::Partial(least) => {
                    return Ok(CollapsedBallZone::Open(CollapsedOffset {
                        radius: least,
                        partial: true,
                    }))
                }
                EdgeMatch::None => face.offset(off, tol),
                EdgeMatch::Full => {
                    // (solidcraft #23594) read where the ball touches the face in the edge's
                    // middle and at its ends, as `edge_match` read it, where it was solved
                    let mid_station = (EDGE_STATIONS / 2) as usize;
                    let ends = [
                        contact_uv(contacts, 0, i),
                        contact_uv(contacts, EDGE_STATIONS as usize, i),
                    ];
                    // a contact that reads nothing is read at the edge's point, as
                    // `edge_match` reads it
                    let at_contact = match contact_uv(contacts, mid_station, i) {
                        Some(at) => focal_at(k, base, at, off, tol)?,
                        None => None,
                    };
                    let read = match at_contact {
                        Some(read) => Some(read),
                        None => focal_at(k, base, uv, off, tol)?,
                    };
                    let Some((collapsed, Bending { k_max, .. })) = read else {
                        return Ok(CollapsedBallZone::Unclassified);
                    };
                    // the face's radius there, the one named
                    if let Some(slot) = focal.get_mut(i) {
                        *slot = Some((off, 1.0 / k_max, base.clone(), ends));
                    }
                    collapsed
                }
            }
        } else {
            face.offset(off, tol)
        };
        if let (Some(f), Some(o)) = (faces.get_mut(i), offsets.get_mut(i)) {
            *f = face;
            *o = offset;
        }
    }
    let collapsed = |q: &BlendQuadric| {
        matches!(
            q.kind,
            QuadricKind::Line | QuadricKind::Point | QuadricKind::Circle
        )
    };
    let Some(c) = offsets.iter().position(collapsed) else {
        return Ok(CollapsedBallZone::Unclassified);
    };
    let (Some(&axis), Some(&other), Some(face), Some(focal)) = (
        offsets.get(c),
        offsets.get(1 - c),
        faces.get(c),
        focal.get(c),
    ) else {
        return Ok(CollapsedBallZone::Unclassified);
    };
    // the other face's offset must be read to judge the ends
    if other.kind == QuadricKind::None {
        return Ok(CollapsedBallZone::Unclassified);
    }
    let face_radius = focal.as_ref().map_or(
        if face.kind == QuadricKind::Torus {
            face.tube
        } else {
            face.radius
        },
        |(_, rho, _, _)| *rho,
    );

    // each end of the edge: does the plane through it square to the edge hold the centre?
    let (from, to) = (ivl.min(), ivl.max());
    for (end, (t, far)) in [(from, to), (to, from)].into_iter().enumerate() {
        let pv = curve.evaluate(k, t, 1, true, false)?;
        let (Some(&v), Some(&d)) = (pv.first(), pv.get(1)) else {
            return Ok(CollapsedBallZone::Unclassified);
        };
        let Ok(along) = d.unitize() else {
            return Ok(CollapsedBallZone::Unclassified);
        };
        let far = curve.evaluate_point(k, far)?;
        if end_runs_on(b, e, v, tol, joined)? {
            continue;
        }
        // the collapsed offset as it is at this end: (solidcore #2652) a focal curve read again
        // at the end's own foot, (solidcraft #23594) or where the ball touches the face there
        let here = if let Some((off, _, base, ends)) = focal.as_ref() {
            let at = if let Some(uv) = ends.get(end).copied().flatten() {
                uv
            } else {
                let domain = base.natural_uv_domain_with_nurb(k)?;
                let dropped =
                    base.drop_point::<NoObject>(k, v, &domain, &DropPointOptions::default())?;
                if !dropped.success {
                    return Ok(CollapsedBallZone::Unclassified);
                }
                dropped.result_uv
            };
            let Some(at_end) = focal_offset(k, base, at, *off, tol)? else {
                return Ok(CollapsedBallZone::Unclassified);
            };
            at_end
        } else {
            axis
        };
        // (#18190) the edge ends on a side face it crosses, which holds the ball's one touch
        // point on the other face: the round ends in that face, its end running down to the
        // touch point on the other face's edge with it, so its rail on the other face is that
        // one point on the face's boundary and it takes the whole of the face there
        // (a face not judged, its drop failing, is not taken to hold it). A flat side
        // that holds the ball's centre too is not that: it cuts the ball in the blend's own
        // section, so the blend ends on it in that section, whole, down to the touch point,
        // and the end is judged by the plane square to the edge, as any other. (Not for a
        // round with a concave edge at that end, a wall's foot or a notch's floor: there the
        // two ends' arcs are made one across the touch point, a pole of the ball's face,
        // which must keep a vertex. Where the blend runs on past the edge's other end and does
        // not come back to that side there ([`runs_on_clear_of`]), there is no second arc to
        // make one with, so a wall's foot that passes through that pole ([`FOOT_AT_POLE`]) ends
        // it as a convex edge does, whether or not the side reaches as far as the centre. That
        // holds for a wall square to the round it meets ([`square_to`]): beside a slanted one the
        // round's arc on the ball is not the edge)
        let side_holds_touch = match (touches_at_one_point(&other), faces.get(usize::from(c == 0)))
        {
            (true, Some(other_face)) => {
                let crossed = side_faces_crossed(k, b, e, v, along, tol)?.unwrap_or_default();
                let centre = fixed_centre(&here, &other, v, approx);
                match centre.and_then(|c| Some((c, other_face.foot(c)?))) {
                    Some((centre, touch)) if !crossed.is_empty() => {
                        faces_hold(k, b, &crossed, touch, approx)? == Some(true)
                            && !(faces_hold(k, b, &crossed, centre, approx)? == Some(true)
                                && planes_hold(k, b, &crossed, centre, approx)?
                                && (chamfer || edges_at_end_convex(k, b, e, v, tol)?))
                            && !(square_to(&here, &other, face_radius, tol * FOOT_AT_POLE)
                                && planes_hold(k, b, &crossed, centre, tol * FOOT_AT_POLE)?
                                && runs_on_clear_of(b, e, far, tol, joined, &crossed)?)
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        let closes = if side_holds_touch {
            false
        } else if focal.is_some() {
            // (solidcore #2652) the focal curve at the end crosses the plane square to the
            // edge (the face's normal there is square to the edge), or (along it) lies in it
            here.kind == QuadricKind::Point
                || here.dir.dot(along).abs() <= EFF_ZERO_SQRT
                || other.distance(here.point) <= approx
        } else if axis.kind == QuadricKind::Point {
            (axis.point - v).dot(along).abs() <= approx
        } else if axis.kind == QuadricKind::Circle {
            // a collapsed torus's centre circle crossing the plane through v square to the edge
            let w = across(along, axis.dir);
            let w_len = w.length();
            if w_len <= EFF_ZERO_SQRT {
                (axis.point - v).dot(along).abs() <= approx
            } else if axis.radius <= EFF_ZERO {
                false
            } else {
                let denom = axis.radius * w_len;
                let d = (v - axis.point).dot(along) / denom;
                if d.abs() > 1.0 + approx / denom {
                    false
                } else {
                    let cos_t = d.clamp(-1.0, 1.0);
                    let sin_t = (1.0 - cos_t * cos_t).sqrt();
                    let e1 = w * (1.0 / w_len);
                    let e2 = axis.dir.cross(e1);
                    let p0 = axis.point + (e1 * cos_t + e2 * sin_t) * axis.radius;
                    let p1 = axis.point + (e1 * cos_t - e2 * sin_t) * axis.radius;
                    let nearest = if p0.distance(v) <= p1.distance(v) {
                        p0
                    } else {
                        p1
                    };
                    other.distance(nearest) <= approx
                }
            }
        } else {
            let across_plane = axis.dir.dot(along);
            if across_plane.abs() <= EFF_ZERO_SQRT {
                // the axis lies in the plane (or misses it)
                (axis.point - v).dot(along).abs() <= approx
            } else {
                let x = axis.point + axis.dir * ((v - axis.point).dot(along) / across_plane);
                other.distance(x) <= approx
            }
        };
        if !closes {
            return Ok(CollapsedBallZone::Open(CollapsedOffset {
                radius: face_radius,
                partial: false,
            }));
        }
    }
    // (solidcore #3650) or both collapsed onto curves that cross: lines (#17379), or a line
    // or circle and a circle
    let curve = |q: &BlendQuadric| matches!(q.kind, QuadricKind::Line | QuadricKind::Circle);
    if focal.is_none()
        && (touches_at_one_point(&other) || (curve(&axis) && curve(&other)))
        && fixed_centre(&axis, &other, mid, approx).is_some()
    {
        return Ok(CollapsedBallZone::ClosedPointBall);
    }
    Ok(CollapsedBallZone::Unclassified)
}

/// Not the fork's (#18190): whether a ball touching a face whose offset is `other` (not
/// collapsed: a plane, sphere, cylinder or cone) touches it at one point, the foot of its
/// centre, and its centre on a collapsed offset is found in closed form ([`fixed_centre`]).
fn touches_at_one_point(other: &BlendQuadric) -> bool {
    matches!(
        other.kind,
        QuadricKind::Plane | QuadricKind::Sphere | QuadricKind::Cylinder | QuadricKind::Cone
    )
}

/// Not the fork's (#18190, #17379): the fixed centre of a ball whose offset of one face is
/// `collapsed` (a point, a line, or a circle: a torus's centre circle) and of the other `other`
/// (a plane, sphere, cylinder, cone, or (solidcore #3650) a second line or circle,
/// [`curves_cross`]): that point, or where the curve crosses `other`, nearest `near`. `None`
/// where they do not cross transversally.
fn fixed_centre(
    collapsed: &BlendQuadric,
    other: &BlendQuadric,
    near: Point3,
    tol: f64,
) -> Option<Point3> {
    match collapsed.kind {
        QuadricKind::Point => Some(collapsed.point),
        QuadricKind::Line | QuadricKind::Circle
            if matches!(other.kind, QuadricKind::Line | QuadricKind::Circle) =>
        {
            curves_cross(collapsed, other, near, tol)
        }
        QuadricKind::Line => {
            // in a frame at the line's point, so `other`'s implicit constant is read from its
            // own place relative to the line, not from a world origin far away
            let (p, d) = (collapsed.point, collapsed.dir);
            let mut local = *other;
            local.point = other.point - p;
            let (a, b, c) = local.implicit();
            let times = |x: Vec3| {
                let [r0, r1, r2] = a;
                Vec3::new(
                    r0[0] * x.x + r0[1] * x.y + r0[2] * x.z,
                    r1[0] * x.x + r1[1] * x.y + r1[2] * x.z,
                    r2[0] * x.x + r2[1] * x.y + r2[2] * x.z,
                )
            };
            // qa t^2 + 2 qb t + qc = 0 for x = t d (the line's point at the frame's origin)
            let qa = d.dot(times(d));
            let qb = b[0] * d.x + b[1] * d.y + b[2] * d.z;
            let qc = c;
            let roots = if qa == 0.0 {
                if qb == 0.0 {
                    return None;
                }
                [-qc / (2.0 * qb); 2]
            } else {
                let disc = qb * qb - qa * qc;
                if disc < 0.0 {
                    return None;
                }
                let s = disc.sqrt();
                [(-qb - s) / qa, (-qb + s) / qa]
            };
            roots
                .into_iter()
                .map(|t| p + d * t)
                .min_by(|x, y| x.distance(near).total_cmp(&y.distance(near)))
        }
        QuadricKind::Circle => {
            let mut reach = tol.max(collapsed.radius);
            for x in [collapsed, other] {
                if x.kind != QuadricKind::Plane {
                    reach = reach.max(near.distance(x.point));
                }
            }
            let ang_tol = tol / reach.max(tol);
            if other.kind == QuadricKind::Plane {
                let w = across(other.dir, collapsed.dir);
                let w_len = w.length();
                if w_len <= EFF_ZERO_SQRT || collapsed.radius <= EFF_ZERO {
                    return None;
                }
                let cos_t =
                    (other.point - collapsed.point).dot(other.dir) / (collapsed.radius * w_len);
                if cos_t.abs() >= 1.0 {
                    return None;
                }
                let sin_t = (1.0 - cos_t * cos_t).sqrt();
                if w_len * sin_t <= ang_tol {
                    return None;
                }
                let e1 = w * (1.0 / w_len);
                let e2 = collapsed.dir.cross(e1);
                let p0 = collapsed.point + (e1 * cos_t + e2 * sin_t) * collapsed.radius;
                let p1 = collapsed.point + (e1 * cos_t - e2 * sin_t) * collapsed.radius;
                return Some(if p0.distance(near) <= p1.distance(near) {
                    p0
                } else {
                    p1
                });
            }
            let p = curve_crosses_quadric(collapsed, other, near, ang_tol)?;
            (other.distance(p) <= tol && collapsed.distance(p) <= tol).then_some(p)
        }
        _ => None,
    }
}

/// Not the fork's (#18190): the faces at the edge `e`'s end `at` (its vertex) other than the
/// edge's own, that the edge crosses there (`along`, its unit tangent, not square to the
/// face's normal at `at`: the face is not tangent to the edge, as it is at a smooth end): an
/// edge ends on such a face, and a round along it ends in that face, not in the plane square
/// to the edge. `None` where the end's point does not drop onto one of them (not judged).
///
/// # Errors
///
/// Those of the topology lookups, the drops and the evaluations.
fn side_faces_crossed(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    at: Point3,
    along: Vec3,
    tol: f64,
) -> Result<Option<Vec<FaceId>>> {
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    use crate::topology::{edge, vertex};
    let own = edge::faces(b, e, None)?;
    let (start, end) = edge::start_end_vertices(b, e)?;
    let mut crossed = Vec::new();
    for v in [start, end].into_iter().flatten() {
        if vertex::point(b, v)?.distance(at) > tol {
            continue;
        }
        for f in vertex::faces(b, v)? {
            if own.contains(&f) || crossed.contains(&f) {
                continue;
            }
            let Some(surface) = b.face(f)?.surface.as_ref() else {
                return Ok(None);
            };
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let dropped =
                surface.drop_point::<NoObject>(k, at, &domain, &DropPointOptions::default())?;
            if !dropped.success {
                return Ok(None);
            }
            let (_, n) = point_and_normal(k, surface, dropped.result_uv)?;
            if n.dot(along).abs() > EFF_ZERO_SQRT {
                crossed.push(f);
            }
        }
    }
    Ok(Some(crossed))
}

/// Not the fork's (#18190): whether every face of `faces` holds `point` (its surface passes
/// within `tol` of it); `None` where the point does not drop onto one (not judged).
///
/// # Errors
///
/// Those of the topology lookups, the drops and the evaluations.
fn faces_hold(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    point: Point3,
    tol: f64,
) -> Result<Option<bool>> {
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    for &f in faces {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(None);
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let dropped =
            surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
        if !dropped.success {
            return Ok(None);
        }
        // accepted only within `tol`: a distance that is not a number holds nothing
        let distance = surface
            .evaluate_point(k, dropped.result_uv)?
            .distance(point);
        if !(distance.is_finite() && distance <= tol) {
            return Ok(Some(false));
        }
    }
    Ok(Some(true))
}

/// Not the fork's: whether a ball of `radius` with its centre on the axis `line` meets the flat
/// face offset to `other` square: over the ball's radius the axis leaves the plane's normal by at
/// most `tol`. The ball then touches the round about that axis along the edge itself.
fn square_to(line: &BlendQuadric, other: &BlendQuadric, radius: f64, tol: f64) -> bool {
    line.kind == QuadricKind::Line
        && other.kind == QuadricKind::Plane
        && line.dir.cross(other.dir).length() * radius <= tol
}

/// Not the fork's: whether the blend runs on past the edge `e`'s end `at` ([`end_runs_on`]) over
/// edges that do not end on a face of `sides`. A second arc about the same centre does: a wall's
/// half-round end drawn as two arcs, both ending on the face at its foot.
///
/// # Errors
///
/// Those of the topology lookups.
fn runs_on_clear_of(
    b: &Brep,
    e: EdgeId,
    at: Point3,
    tol: f64,
    joined: &[EdgeId],
    sides: &[FaceId],
) -> Result<bool> {
    use crate::topology::{edge, vertex};
    let mut runs_on = false;
    let (start, end) = edge::start_end_vertices(b, e)?;
    for v in [start, end].into_iter().flatten() {
        if vertex::point(b, v)?.distance(at) > tol {
            continue;
        }
        for next in vertex::edges(b, v, None)? {
            if next == e || !joined.contains(&next) {
                continue;
            }
            runs_on = true;
            let (from, to) = edge::start_end_vertices(b, next)?;
            for w in [from, to].into_iter().flatten().filter(|&w| w != v) {
                if vertex::faces(b, w)?.iter().any(|f| sides.contains(f)) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(runs_on)
}

/// Not the fork's: how near a wall's foot must pass the pole of the ball that ends on it, as a
/// share of the body's tolerance ([`ball_zone_state`]). A foot farther off, though within the
/// tolerance, leaves a strip of the wall between the two that the blend does not take away.
const FOOT_AT_POLE: f64 = 1.0e-3;

/// Not the fork's: whether every face of `faces` is flat and its plane passes within `tol` of
/// `point`. The whole plane is asked, not the part of it the face's surface covers: a side cuts
/// the ball square through its centre also where the centre lies past the side's own edge.
///
/// # Errors
///
/// Those of the topology lookups and the evaluations.
fn planes_hold(k: &Kernel, b: &Brep, faces: &[FaceId], point: Point3, tol: f64) -> Result<bool> {
    for &f in faces {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(false);
        };
        let plane = surface.is_planar(k, EFF_ZERO)?;
        // a flat box's normal need not be a unit vector; one of no direction holds nothing
        let Ok(normal) = plane.normal.unitize() else {
            return Ok(false);
        };
        let distance = normal.dot(point - plane.point).abs();
        if !(plane.is_planar && distance <= tol) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not the fork's: whether every edge at the edge `e`'s end `at` (its vertex), `e` among them,
/// is convex: the material turns less than half a turn about each.
///
/// # Errors
///
/// Those of the topology lookups and the sector tests.
fn edges_at_end_convex(k: &Kernel, b: &mut Brep, e: EdgeId, at: Point3, tol: f64) -> Result<bool> {
    use crate::blend::fillet_solver::p5::is_concave_edge;
    use crate::topology::{edge, vertex};
    let (start, end) = edge::start_end_vertices(b, e)?;
    for v in [start, end].into_iter().flatten() {
        if vertex::point(b, v)?.distance(at) > tol {
            continue;
        }
        for x in vertex::edges(b, v, None)? {
            if is_concave_edge(k, b, x)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Not the fork's (#16768): whether a round's definition is a rolling ball's of one radius
/// `|off|` (within `tol`): the ball's circle as its section (order 1), no radius law, no
/// chamfer and equal offsets from both supports. Such a round is the envelope of the balls
/// along its spine, every point of it at the ball's radius from the spine across it.
fn round_of_one_radius(
    order: u32,
    law: bool,
    chamfer: bool,
    offsets: [f64; 2],
    off: f64,
    tol: f64,
) -> bool {
    let [o0, o1] = offsets;
    order == 1
        && !law
        && !chamfer
        && (o0.abs() - o1.abs()).abs() <= tol
        && (o0.abs() - off.abs()).abs() <= tol
}

/// Not the fork's (#16768): whether the face `surface` at `uv` (on the edge) has an offset by
/// `off` (the ball's signed offset along its normal) that collapses, read from the face's
/// definition, never from a net or from samples:
///
/// - an analytic cylinder, sphere or torus ([`BlendQuadric::from_surface`] reads their own
///   data), or a surface of revolution that is one (a round turned about an axis, as a
///   round along a circular edge is: its rational net is the surface itself, the profile
///   turned exactly, not an approximation of a definition, so the torus the recognisers read
///   off it is the face): its offset is its axis, its centre or its tube's circle
///   ([`QuadricKind::Line`], [`QuadricKind::Point`], [`QuadricKind::Circle`]), its radius
///   (a torus's tube radius) the ball's within `tol` with the ball on its inner side;
/// - a round of one radius ([`round_of_one_radius`]) with the ball on its spine's side
///   (its curvature toward the ball positive): every point of it is that radius from the
///   spine, so its offset by that radius toward the spine is the spine.
///
/// The collapse is of the whole face's offset, so it holds wherever along the edge the
/// ball would touch it. Any other face (a B-spline, or a procedural blend's net, even one
/// recognised as a quadric) is not judged collapsed (`false`).
///
/// # Errors
///
/// Those of the evaluations.
fn offset_collapses_by_definition(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    off: f64,
    tol: f64,
) -> Result<bool> {
    match surface.kind() {
        SurfaceKind::Cone(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_)
        | SurfaceKind::SurfOfRevolution(_) => {
            let face = BlendQuadric::from_surface(k, surface, uv, tol)?;
            Ok(matches!(
                face.offset(off, tol).kind,
                QuadricKind::Line | QuadricKind::Point | QuadricKind::Circle
            ))
        }
        SurfaceKind::ProceduralBlend(pb) => {
            let offsets = [pb.offset(0).unwrap_or(0.0), pb.offset(1).unwrap_or(0.0)];
            if !round_of_one_radius(
                pb.order(),
                pb.law().is_some(),
                pb.chamfer().is_some(),
                offsets,
                off,
                tol,
            ) {
                return Ok(false);
            }
            // the spine on the ball's side: the face curves toward the ball (by 1 / radius)
            Ok(bending_toward_ball(k, surface, uv, off)?.is_some_and(|b| b.k_max > 0.0))
        }
        _ => Ok(false),
    }
}

/// Not the fork's: the radius of the face `surface` at `uv` (on the edge) where the ball, its
/// centre's signed offset along the face's normal `off`, is wider than the face by the face's
/// definition, never from a net or from samples: an analytic cylinder, sphere or torus, or a
/// surface of revolution that is one, with the ball on its inner side and its radius (a torus's
/// tube radius) less than the ball's by more than `tol`
/// ([`BlendQuadric::narrower_than_a_ball`]).
///
/// Such a face curves toward the ball by 1 / its radius across it at every point, so a ball
/// of a larger radius touching it there cuts into it: no ball of that size rolls on the face
/// anywhere along the edge. `None` for any other face: a round's net is not judged so, as the
/// side of it its spine is on is not read from its definition here.
///
/// # Errors
///
/// Those of the evaluations.
fn narrower_than_the_ball_by_definition(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
    off: f64,
    tol: f64,
) -> Result<Option<f64>> {
    match surface.kind() {
        SurfaceKind::Cone(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_)
        | SurfaceKind::SurfOfRevolution(_) => {
            Ok(BlendQuadric::from_surface(k, surface, uv, tol)?.narrower_than_a_ball(off, tol))
        }
        _ => Ok(None),
    }
}

/// The solver's two faces as its edge's middle finds them, for the judgements read from a
/// face's definition: `judge` is given each face's base surface, the middle's foot on it,
/// the centre's signed offset along the face's normal of a ball of `radius` on the side the
/// solver's offset of the face is on (as [`ball_zone_open_at_an_end`] reads it) and the
/// body's tolerance; it returns `true` to stop. The faces stop being judged at one the edge's
/// middle does not drop onto, and none is judged for a solver without its edge use, its
/// edge's curve or an offset surface.
///
/// # Errors
///
/// Those of the drops, the evaluations, the topology lookups and `judge`.
fn judge_faces_at_the_edge_middle(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &Brep,
    radius: f64,
    mut judge: impl FnMut(&Surface, Point2, f64, f64) -> Result<bool>,
) -> Result<()> {
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    use crate::topology::edge;
    // (a solver without its edge use or its edge's curve proves nothing: not judged)
    let Some(eu0) = ops.solver().edgeuse(0)? else {
        return Ok(());
    };
    let Some(e) = eu::edge(b, eu0)? else {
        return Ok(());
    };
    let Some(curve) = edge::evaluation_curve(b, e)? else {
        return Ok(());
    };
    let ivl = edge::interval(b, e)?;
    let tol = b.tolerance();
    let mid = curve.evaluate_point(k, ivl.evaluate(0.5))?;
    for i in 0..2 {
        let (base, n, uv) = {
            let Some(off) = ops.solver().surface(i)? else {
                return Ok(());
            };
            let base = off.surface.base_surface().clone();
            let domain = base.natural_uv_domain_with_nurb(k)?;
            let dropped =
                base.drop_point::<NoObject>(k, mid, &domain, &DropPointOptions::default())?;
            if !dropped.success {
                return Ok(());
            }
            let uv = dropped.result_uv;
            let (_, n) = point_and_normal(k, &base, uv)?;
            (base, n, uv)
        };
        // the ball's side of the face: its centre's signed offset along the face's normal
        let Some(slot) = ops.solver_mut().surface_mut(i)? else {
            return Ok(());
        };
        let signed = slot
            .surface
            .surface
            .signed_offset_along_extending(k, uv, n)?;
        let off = if signed < 0.0 { -radius } else { radius };
        if judge(&base, uv, off, tol)? {
            return Ok(());
        }
    }
    Ok(())
}

/// Not the fork's (#16768): whether a constant ball of `radius` is as wide as one of the
/// solver's two faces, so that the face's offset by the ball, the surface its centre rolls
/// on, collapses ([`offset_collapses_by_definition`]: decided from the face's definition).
/// The side the ball is on is read from the solver's offset of the face at the edge's
/// middle, as [`ball_zone_open_at_an_end`] reads it. `false` where the edge's middle does not
/// drop onto a face.
///
/// `false` too for a solver without its edge use, its edge's curve or an offset surface.
///
/// # Errors
///
/// Those of the drops, the evaluations and the topology lookups.
pub fn ball_as_wide_as_a_face_along_the_edge(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &Brep,
    radius: f64,
) -> Result<bool> {
    let mut collapses = false;
    judge_faces_at_the_edge_middle(ops, k, b, radius, |base, uv, off, tol| {
        collapses = offset_collapses_by_definition(k, base, uv, off, tol)?;
        Ok(collapses)
    })?;
    Ok(collapses)
}

/// Not the fork's: where a constant ball of `radius` is wider than one of the solver's two
/// faces by the face's definition ([`narrower_than_the_ball_by_definition`]), that face's
/// radius, the lesser where both are: no ball of `radius` rolls on such a face, and one of a
/// radius below the face's does not cut into it. The faces are found as
/// [`ball_as_wide_as_a_face_along_the_edge`] finds them. `None` where neither face is such a
/// face.
///
/// # Errors
///
/// Those of the drops, the evaluations and the topology lookups.
pub fn ball_wider_than_a_face_along_the_edge(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &Brep,
    radius: f64,
) -> Result<Option<f64>> {
    let mut least: Option<f64> = None;
    judge_faces_at_the_edge_middle(ops, k, b, radius, |base, uv, off, tol| {
        if let Some(width) = narrower_than_the_ball_by_definition(k, base, uv, off, tol)? {
            least = Some(least.map_or(width, |l| l.min(width)));
        }
        Ok(false)
    })?;
    Ok(least)
}

/// [`ball_past_an_end`]'s refusal: the edge's end the ball lies past, and the radius at which
/// it first has a section of the round between the edge's ends (an open bound).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PastAnEnd {
    /// The vertex point of the end whose End's plane every ball on the edge's faces lies past.
    pub at: Point3,
    /// The radius below which the ball touching the face on its far tangent edge lies on the
    /// span's side of that plane again: the largest that has a section between the ends.
    pub radius: f64,
}

/// One of a face's two tangent edges at the blended edge's ends: its vertex on the blended
/// edge, its unit direction away from it and its length (a straight edge).
#[derive(Debug, Clone, Copy)]
struct TangentLine {
    vertex: Point3,
    dir: Vec3,
    length: f64,
}

/// Not the fork's (#14846): for a constant ball of `radius` (`None`: the solver's own),
/// whether every ball touching the edge's two faces lies past the plane through an end of the
/// edge square to it, so that the round has no section between the edge's ends: its rail on
/// one face leaves that face before either end and the ball rolls on the faces beyond.
/// Returns that end and the largest radius whose round has a section between the ends;
/// `None` where it has one, where the edge is closed, and where this is not judged.
///
/// Judged where one face F of the edge is a plane or a cylinder that ends at both of the
/// edge's ends in a straight edge tangent to the face beyond (the R3 round of a block's rim
/// between two of its planes, the edge the round's crease with a pocket), and the other face
/// is a plane, a sphere, a cylinder or a cone. A ball touching F along one of those edges T
/// has its centre on the line T moved by the ball along F's normal (constant along T), and on
/// the other face's offset: the two meet in closed form (a quadratic along the line), the
/// point whose foot lies on T nearest the blended edge. Where both of those balls lie past
/// one end's plane by more than the solver's approximation tolerance (a quick test), the end
/// is refused only once every ball touching F at a foot within F and the other face's
/// quadric is PROVEN to lie past that plane by more than that tolerance: an outward-rounded
/// enclosure of all of their centres, over a bound of F's feet taken from enclosures of F's
/// boundary edges (`past_end::every_ball_on_face_past_plane`, which documents the argument).
/// Nothing is assumed of how the balls are ordered across F. Where that is not proven (an
/// edge of F whose curve has no enclosure, the subdivision's budget spent, or a ball
/// somewhere on F on the span's side), the end is not judged and the round is built as it
/// would be without this refusal. An end where the chain runs on into one of `joined` (the
/// next round) is not an End and is not judged.
///
/// The radius named is computed from the same closed form, never by building: the root,
/// bisected to rounding on `(0, radius)`, of the signed distance from that end's plane of the
/// ball on F's far tangent edge (at radius 0 that ball is the far end's vertex, inside the
/// span).
///
/// # Errors
///
/// Those of the drops, the evaluations, the topology lookups and the tangency test;
/// [`SolidError::PortInvariant`] for a solver without its edge use, its edge's curve or its
/// offset surfaces.
pub fn ball_past_an_end(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &mut Brep,
    radius: Option<f64>,
    joined: &[EdgeId],
) -> Result<Option<PastAnEnd>> {
    use crate::curve::curve::CurveKind;
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    use crate::topology::{edge, vertex};
    let eu0 = ops
        .solver()
        .edgeuse(0)?
        .ok_or_else(|| SolidError::port_invariant(OP, "the solver's edge use"))?;
    let e =
        eu::edge(b, eu0)?.ok_or_else(|| SolidError::port_invariant(OP, "the edge use's edge"))?;
    if edge::is_closed(b, e)? {
        return Ok(None);
    }
    let curve = edge::evaluation_curve(b, e)?
        .ok_or_else(|| SolidError::port_invariant(OP, "the edge's evaluation curve"))?
        .clone();
    let ivl = edge::interval(b, e)?;
    let tol = b.tolerance();
    let approx = ops.solver().approx_tol_3d;
    let tangency = ops.solver().tangency_tolerance;
    let mid = curve.evaluate_point(k, ivl.evaluate(0.5))?;

    // each face's quadric and the ball's signed offset of it (the solver's, as
    // `ball_zone_open_at_an_end` reads them)
    let mut faces = [BlendQuadric::default(); 2];
    let mut offs = [0.0; 2];
    for i in 0..2 {
        let slot = ops
            .solver_mut()
            .surface_mut(i)?
            .ok_or_else(|| SolidError::port_invariant(OP, "the solver's support surface"))?;
        let (face, n, uv) = {
            let base = slot.surface.base_surface();
            let domain = base.natural_uv_domain_with_nurb(k)?;
            let dropped =
                base.drop_point::<NoObject>(k, mid, &domain, &DropPointOptions::default())?;
            if !dropped.success {
                return Ok(None);
            }
            let uv = dropped.result_uv;
            let face = BlendQuadric::from_surface(k, base, uv, tol)?;
            let (_, n) = point_and_normal(k, base, uv)?;
            (face, n, uv)
        };
        let mut off = slot
            .surface
            .surface
            .signed_offset_along_extending(k, uv, n)?;
        if let Some(r) = radius {
            off = if off < 0.0 { -r } else { r };
        }
        if let (Some(f), Some(o)) = (faces.get_mut(i), offs.get_mut(i)) {
            *f = face;
            *o = off;
        }
    }
    let r = offs[0].abs();
    if r.is_nan() || r <= 0.0 || (offs[1].abs() - r).abs() > tol {
        return Ok(None);
    }

    // the edge's two ends: their points and the unit tangents into the span
    let ends = {
        let first = curve.evaluate(k, ivl.min(), 1, true, false)?;
        let last = curve.evaluate(k, ivl.max(), 1, true, false)?;
        let (Some(&p0), Some(&d0), Some(&p1), Some(&d1)) =
            (first.first(), first.get(1), last.first(), last.get(1))
        else {
            return Ok(None);
        };
        let (Ok(d0), Ok(d1)) = (d0.unitize(), d1.unitize()) else {
            return Ok(None);
        };
        [(p0, d0), (p1, -d1)]
    };
    let (start, end) = edge::start_end_vertices(b, e)?;
    let vertices = [start, end];

    for f in 0..2 {
        let (Some(&face), Some(&other), Some(&off), Some(&off_other)) =
            (faces.get(f), faces.get(1 - f), offs.get(f), offs.get(1 - f))
        else {
            return Ok(None);
        };
        if !matches!(face.kind, QuadricKind::Plane | QuadricKind::Cylinder)
            || matches!(other.kind, QuadricKind::None | QuadricKind::Torus)
        {
            continue;
        }
        let Some(eu_f) = ops.solver().edgeuse(f)? else {
            continue;
        };
        let Some(topo_face) = eu::face(b, eu_f)? else {
            continue;
        };
        // F's straight edges at the blended edge's two ends, each tangent to the face beyond
        let mut lines = Vec::new();
        for &(at, _) in &ends {
            let Some(v) = vertices
                .iter()
                .flatten()
                .copied()
                .find(|&v| vertex::point(b, v).is_ok_and(|p| p.distance(at) <= tol))
            else {
                return Ok(None);
            };
            let mut others = vertex::edges(b, v, Some(topo_face))?
                .into_iter()
                .filter(|&x| x != e);
            let (Some(side), None) = (others.next(), others.next()) else {
                break;
            };
            let is_line =
                edge::curve(b, side)?.is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)));
            if !is_line
                || !crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
                    k, b, side, tangency,
                )?
                .0
            {
                break;
            }
            let Some(far) = edge::other_vertex(b, side, Some(v))? else {
                break;
            };
            let near = vertex::point(b, v)?;
            let along = vertex::point(b, far)? - near;
            let length = along.length();
            let Ok(dir) = along.unitize() else {
                break;
            };
            lines.push(TangentLine {
                vertex: near,
                dir,
                length,
            });
        }
        let (Some(&ta), Some(&tb), 2) = (lines.first(), lines.get(1), lines.len()) else {
            continue;
        };
        // F's normal along each line (constant along a plane's or a cylinder's straight edge),
        // as the surface's at the line's vertex
        let normal_at =
            |k: &Kernel, ops: &dyn FilletSolverOps, p: Point3| -> Result<Option<Vec3>> {
                let off = ops.solver().surface(f)?.ok_or_else(|| {
                    SolidError::port_invariant(OP, "the solver's support surface")
                })?;
                let base = off.surface.base_surface();
                let domain = base.natural_uv_domain_with_nurb(k)?;
                let dropped =
                    base.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
                if !dropped.success || dropped.gap > tol {
                    return Ok(None);
                }
                Ok(point_and_normal(k, base, dropped.result_uv)?
                    .1
                    .unitize()
                    .ok())
            };
        let (Some(na), Some(nb)) = (normal_at(k, ops, ta.vertex)?, normal_at(k, ops, tb.vertex)?)
        else {
            continue;
        };
        let lines = [(ta, na), (tb, nb)];
        let sign = |x: f64| if x < 0.0 { -1.0 } else { 1.0 };
        // F as a chart of its feet, with the centres of the balls of radius r on them
        let chart = if face.kind == QuadricKind::Plane {
            past_end::FaceChart::plane(&face, na, sign(off) * r)
        } else {
            past_end::FaceChart::cylinder(&face, ta.vertex, na, sign(off) * r)
        };
        // the signed distances from end `a`'s plane of the balls of radius `s` on the two
        // lines (`None`: one has no ball, not judged)
        let beyond = |s: f64, a: usize| -> Option<[f64; 2]> {
            let (pa, da) = *ends.get(a)?;
            let other = other.offset(sign(off_other) * s, tol);
            let mut out = [0.0; 2];
            for (slot, (line, n)) in out.iter_mut().zip(lines) {
                let centre = ball_on_line(line, n * (sign(off) * s), &other, tol)?;
                *slot = (centre - pa).dot(da);
            }
            Some(out)
        };
        for (a, &(at, along)) in ends.iter().enumerate() {
            if end_runs_on(b, e, at, tol, joined)? {
                continue;
            }
            let Some(sigma) = beyond(r, a) else {
                continue;
            };
            if !sigma.iter().all(|&d| d < -approx) {
                continue;
            }
            // every ball on F past the plane, not only those on its tangent edges
            let proven = match &chart {
                Some(chart) => past_end::every_ball_on_face_past_plane(
                    k,
                    b,
                    topo_face,
                    chart,
                    &other,
                    sign(off_other) * r,
                    (at, along),
                    approx,
                    tol,
                )?,
                None => false,
            };
            if !proven {
                continue;
            }
            // the largest radius whose far ball is on the span's side: the far line's ball at
            // radius 0 is the far end's vertex, inside the span
            let far = |s: f64| beyond(s, a).map(|d| d[0].max(d[1]));
            let (mut lo, mut hi) = (0.0, r);
            for _ in 0..64 {
                let m = 0.5 * (lo + hi);
                if !(m > lo && m < hi) {
                    break;
                }
                match far(m) {
                    Some(d) if d >= 0.0 => lo = m,
                    Some(_) => hi = m,
                    None => return Ok(None),
                }
            }
            return Ok(Some(PastAnEnd { at, radius: lo }));
        }
    }
    Ok(None)
}

/// The centre of the ball touching a face along the straight `line` (its foot on the line,
/// nearest the line's vertex, between its ends within `tol`), the face's normal there moved
/// by the ball being `shift`, that lies on `other` (the other face's offset by the ball): the
/// line moved by `shift` meets the quadric in a quadratic along it. `None` where it does not.
fn ball_on_line(line: TangentLine, shift: Vec3, other: &BlendQuadric, tol: f64) -> Option<Point3> {
    let (a, bv, c) = other.implicit();
    let q0 = line.vertex + shift;
    let d = line.dir;
    let mul = |m: &[[f64; 3]; 3], v: Vec3| -> Vec3 {
        let row = |i: usize| m.get(i).copied().unwrap_or([0.0; 3]);
        let [r0, r1, r2] = [row(0), row(1), row(2)];
        Vec3::new(
            r0[0] * v.x + r0[1] * v.y + r0[2] * v.z,
            r1[0] * v.x + r1[1] * v.y + r1[2] * v.z,
            r2[0] * v.x + r2[1] * v.y + r2[2] * v.z,
        )
    };
    let b = Vec3::new(bv[0], bv[1], bv[2]);
    // Q(q0 + t d) = qa t^2 + 2 qb t + qc
    let qa = d.dot(mul(&a, d));
    let qb = q0.dot(mul(&a, d)) + b.dot(d);
    let qc = q0.dot(mul(&a, q0)) + 2.0 * b.dot(q0) + c;
    let mut roots = Vec::new();
    if qa.abs() <= EFF_ZERO * (1.0 + qb.abs()) {
        if qb.abs() > EFF_ZERO {
            roots.push(-qc / (2.0 * qb));
        }
    } else {
        let disc = qb * qb - qa * qc;
        if disc < 0.0 {
            return None;
        }
        let root = disc.sqrt();
        roots.push((-qb - root) / qa);
        roots.push((-qb + root) / qa);
    }
    roots
        .into_iter()
        .filter(|&t| t >= -tol && t <= line.length + tol)
        .min_by(|x, y| x.abs().total_cmp(&y.abs()))
        .map(|t| q0 + d * t)
}

/// A rail of a constant ball's round or chamfer whose ends lie within the part's
/// resolution of each other ([`rail_below_resolution`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailBelowResolution {
    /// The distance between the rail's ends.
    pub chord: f64,
    /// The resolution: two of the blend's vertex tolerances (its approximation tolerance),
    /// within which the rail's two end vertices would be one.
    pub resolution: f64,
    /// The largest ball radius on this side of the collapse whose rail is longer than the
    /// resolution (an open bound).
    pub fit: f64,
    /// The ball radius at which the rail closes to a point on the axis (the cone's apex
    /// on it: no rail to resolve).
    pub point_size: f64,
    /// The rail lies on the far side of the axis from the edge (its section runs through
    /// the axis): refused whatever its length, `fit` is then `point_size`.
    pub past_axis: bool,
}

/// A coaxial quadric's trace (offset by `off` along its normal) in the meridian
/// half-plane of `axis` through the edge, as a line `(point, unit direction)` in `(r, h)`:
/// `r` the signed distance from the axis along `radial`, `h` along the axis from
/// `axis_point`. A plane square to the axis, a cylinder or its axis, and a cone are lines
/// there; a sphere, a torus or a plane at an angle to the axis have none (`None`). An
/// offset of a cylinder taken through the axis stays on its far side as `r < 0`. Shifting
/// directly in `(r, h)` avoids rounding `q.point + offset` in world coordinates far from
/// the origin.
fn meridian_line(
    q: &BlendQuadric,
    off: f64,
    axis_point: Point3,
    axis: Vec3,
    ang_tol: f64,
) -> Option<([f64; 2], [f64; 2])> {
    match q.kind {
        QuadricKind::Plane => {
            if q.dir.cross(axis).length() > ang_tol {
                return None;
            }
            let h = (q.point - axis_point).dot(axis) + q.dir.dot(axis) * off;
            Some(([0.0, h], [1.0, 0.0]))
        }
        QuadricKind::Cylinder => Some(([q.radius + q.side * off, 0.0], [0.0, 1.0])),
        QuadricKind::Line => Some(([off.abs(), 0.0], [0.0, 1.0])),
        QuadricKind::Cone => {
            let s = if q.dir.dot(axis) < 0.0 { -1.0 } else { 1.0 };
            let along = [det::sin(q.angle), s * det::cos(q.angle)];
            // through its radius level with where it was read (#39425), else from its apex
            if let Some((at, r)) = q.level {
                let r = r + q.side * off / det::cos(q.angle);
                return Some(([r, (at - axis_point).dot(axis)], along));
            }
            let h = (q.point - axis_point).dot(axis)
                - q.dir.dot(axis) * (q.side * off / det::sin(q.angle));
            Some(([0.0, h], along))
        }
        _ => None,
    }
}

/// How far, in units of the unit roundoff times the largest coordinate of a coaxial
/// round's edge, a face's radius may lie from the one it was made with
/// ([`rail_below_resolution`]): a cylinder worked back out of a quarter circle's NURBS form
/// 2.2e5 from the origin came back 1.5e-11 and 5.8e-11 (about `u` times the coordinates)
/// off (#35336); 1024 leaves room for arcs a few times shorter and is still 5e-8 there, and
/// 1.4e-11 60 from the origin: no modelling size.
const PLACEMENT_ROUNDING_ULPS: f64 = 1024.0;

/// The foot of `m` on a meridian line (its direction a unit vector).
fn foot_on(line: ([f64; 2], [f64; 2]), m: [f64; 2]) -> [f64; 2] {
    let ([px, py], [dx, dy]) = line;
    let s = (m[0] - px) * dx + (m[1] - py) * dy;
    [px + s * dx, py + s * dy]
}

/// Not the fork's (#2546, WR-739): a
/// constant ball's round or chamfer along an arc whose faces are coaxial quadrics that
/// trace lines in the meridian half-plane (a plane square to the axis, a cylinder, a
/// cone) has its spine on a circle about the axis, and each rail is the circle of the
/// ball's contact with a face: an arc similar to the edge, of radius `r_i` where the
/// edge's is `R_e`, so its ends are `C_e |r_i| / R_e` apart for the edge's chord `C_e`.
/// The rail whose ends come within the resolution (two of the solver's approximation
/// tolerances, `2 tol`: its two end vertices would be one) without closing to a point
/// cannot be represented: it is reported with the size that builds, unless the part's own
/// tolerance makes its ends one vertex and the round puts it on the axis (below). The spine
/// point is where the faces' offsets by the ball meet in that half-plane, and the rail
/// point its foot on the face, in closed form; each moves linearly with the ball's
/// radius `t`, so
/// `r_i(t) = R_e + t (r_i - R_e) / d` for the solver's radius `d`, and the rail closes
/// to a point at `t0 = -R_e / g` (`g` that slope) and leaves the resolution at
/// `r_i(t) = 2 tol R_e / C_e`. A rail at a point to rounding (`|r_i| <= EFF_ZERO (1 +
/// R_e) + PLACEMENT_ROUNDING_ULPS u S`, `u` the unit roundoff and `S` the largest
/// coordinate of the edge's ends, middle and the axis point: the ball's centre on the
/// axis, a chamfer as wide as the round it runs round, an equal round meeting a cylinder
/// whose radius carries the rounding of coordinates far from the origin) is not refused:
/// it builds as the cone's apex. Nor is the rail of a round of circular
/// section whose ends the part's own tolerance `t_p` makes one vertex (`C_e |r_i| / R_e <=
/// 2 t_p`) and which the generator puts on the axis (`|r_i| < tol`): it builds as that point,
/// the ball's pole (#31946). A rail on the far side of the axis from
/// the edge (`r_i < 0`: the ball's section runs through the axis, a chamfer wider than the
/// round it runs round) is no blend of the edge whatever its length: it is reported
/// `past_axis`, with `t0` as its fit, the largest size that keeps the rail on the edge's
/// side.
/// `None` for a closed edge, faces of other kinds or placements, and rails on the edge's
/// side longer than the resolution.
///
/// # Errors
///
/// Those of the drops and the evaluations; `SM_ERR_NULL_POINTER` for a solver without
/// its edge use, offset surfaces or edge curve.
pub fn rail_below_resolution(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &Brep,
) -> Result<Option<RailBelowResolution>> {
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    use crate::topology::edge;
    let eu0 = ops.solver().edgeuse(0)?.ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::InputMissing(BlendInput::SolverEdgeuse { rail: 0 }),
        )
    })?;
    let e = eu::edge(b, eu0)?.ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::InputMissing(BlendInput::EdgeuseEdge { edgeuse: eu0 }),
        )
    })?;
    if edge::is_closed(b, e)? {
        return Ok(None);
    }
    let curve = edge::evaluation_curve(b, e)?
        .ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::InputMissing(BlendInput::EdgeCurve { edge: e }),
            )
        })?
        .clone();
    let ivl = edge::interval(b, e)?;
    let tol = b.tolerance();
    let approx = ops.solver().approx_tol_3d;
    let resolution = 2.0 * approx;
    let circular = ops.solver().chamfer.is_none()
        && ops.solver().fsg.as_ref().is_some_and(|fsg| {
            fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular
        });
    let start = curve.evaluate_point(k, ivl.min())?;
    let mid = curve.evaluate_point(k, ivl.evaluate(0.5))?;
    let end = curve.evaluate_point(k, ivl.max())?;

    // each face's quadric there, and its signed offset by the ball
    let mut faces = [BlendQuadric::default(); 2];
    let mut offs = [0.0; 2];
    for i in 0..2 {
        let slot = ops.solver_mut().surface_mut(i)?.ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::InputMissing(BlendInput::SupportSurface { rail: i }),
            )
        })?;
        let (face, n, uv) = {
            let base = slot.surface.base_surface();
            let domain = base.natural_uv_domain_with_nurb(k)?;
            let dropped =
                base.drop_point::<NoObject>(k, mid, &domain, &DropPointOptions::default())?;
            if !dropped.success {
                return Ok(None);
            }
            let uv = dropped.result_uv;
            let face = BlendQuadric::from_surface(k, base, uv, tol)?;
            if face.kind == QuadricKind::None {
                return Ok(None);
            }
            let (_, n) = point_and_normal(k, base, uv)?;
            (face, n, uv)
        };
        let off = slot
            .surface
            .surface
            .signed_offset_along_extending(k, uv, n)?;
        if let (Some(f), Some(o)) = (faces.get_mut(i), offs.get_mut(i)) {
            *f = face;
            *o = off;
        }
    }
    let [fa, fb] = faces;
    let [oa, ob] = offs;
    let d = oa.abs();
    if d <= tol {
        return Ok(None);
    }

    // the common axis, and the meridian half-plane through the edge's middle
    // (a plane's point is the foot of `mid`, on it)
    let reach = coaxial_reach(&fa, &fb, mid, d, tol);
    let Some((axis_point, axis)) = coaxial(&fa, &fb, tol, reach) else {
        return Ok(None);
    };
    let ang_tol = tol / reach.max(tol);
    let edge_radius = across(mid - axis_point, axis).length();
    let edge_chord = across(end - start, axis).length();
    if edge_radius <= tol || edge_chord <= tol {
        return Ok(None);
    }
    let lines = |q: &BlendQuadric, off: f64| meridian_line(q, off, axis_point, axis, ang_tol);
    let (Some(face_a), Some(face_b), Some(off_a), Some(off_b)) = (
        lines(&fa, 0.0),
        lines(&fb, 0.0),
        lines(&fa, oa),
        lines(&fb, ob),
    ) else {
        return Ok(None);
    };
    let Some(centre) = meet(off_a, off_b) else {
        return Ok(None);
    };

    // `r` is a face's radius less the ball's, and a face's radius is known only to the
    // rounding of the world coordinates it was placed or found in: a round's cylinder read
    // back from its NURBS form 2.2e5 from the origin came back up to 5.8e-11 off the radius it
    // was written with (two units in the last place of those coordinates), so an equal round's
    // rail there was a 1e-11 arc or past the axis and refused (#35336). Below that rounding
    // the sign and length of `r` are not resolved: the rail is a point.
    let size = [start, mid, end, axis_point]
        .iter()
        .fold(0.0_f64, |m, p| m.max(p.max_dimension()));
    let point_zero = EFF_ZERO * (1.0 + edge_radius) + PLACEMENT_ROUNDING_ULPS * f64::EPSILON * size;
    let mut worst: Option<RailBelowResolution> = None;
    for face in [face_a, face_b] {
        let r = foot_on(face, centre)[0];
        let chord = edge_chord * r.abs() / edge_radius;
        let past_axis = r < 0.0;
        if r.abs() <= point_zero || (!past_axis && chord > resolution) {
            continue;
        }
        // (#31946) one vertex to the part, and put on the axis by the generator
        if circular && !past_axis && chord <= 2.0 * tol && r < approx {
            continue;
        }
        let slope = (r - edge_radius) / d;
        if slope.abs() <= EFF_ZERO {
            continue;
        }
        let point_size = -edge_radius / slope;
        // on the edge's side: where the rail's ends come to the resolution, short of t0
        let fit = if past_axis {
            point_size
        } else {
            (resolution * edge_radius / edge_chord - edge_radius) / slope
        };
        let rail = RailBelowResolution {
            chord,
            resolution,
            fit: fit.max(0.0),
            point_size,
            past_axis,
        };
        if worst.is_none_or(|w| rail.fit < w.fit) {
            worst = Some(rail);
        }
    }
    Ok(worst)
}

/// Whether the end of `e` at `at` (within `tol`) is a vertex one of `joined` also ends at:
/// the chain runs on there into another blended edge's round.
fn end_runs_on(b: &Brep, e: EdgeId, at: Point3, tol: f64, joined: &[EdgeId]) -> Result<bool> {
    use crate::topology::{edge, vertex};
    if joined.is_empty() {
        return Ok(false);
    }
    let (start, end) = edge::start_end_vertices(b, e)?;
    for v in [start, end].into_iter().flatten() {
        if vertex::point(b, v)?.distance(at) > tol {
            continue;
        }
        for other in vertex::edges(b, v, None)? {
            if other != e && joined.contains(&other) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Not the fork (solidcore #2652): whether the ball about `blend.point` lies on face `ring`
/// (one of no natural quadric) along an arc, so that its offset by the ball collapses there
/// and the round is the ball's piece ([`classify_faces`]); returns that arc's unit axis.
/// Decided from the geometry, within the solver's tolerance: the ball's centre is
/// `blend.point` at every point of `tsects` (it does not move along the edge), and the
/// ball's great circle through the first and last points' feet on the face lies on the face
/// between them, the face's normal through the centre at each of 16 steps (the ball touches
/// it there, it does not cross it). `None` where any of that fails, or the feet are one
/// point or opposite (no one great circle).
///
/// # Errors
///
/// Those of `SetupOffsetValues`, the evaluations and the drops;
/// `SM_ERR_NULL_POINTER` for a solver without its offset surface.
fn ball_on_face_along_arc(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    blend: &ExactBlend,
    ring: usize,
    tsects: &[TsectPnt],
) -> Result<Option<Vec3>> {
    use crate::blend::fillet_solver::p2::eval_offset;
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    const STEPS: u32 = 16;
    let (Some(first), Some(last)) = (tsects.first(), tsects.last()) else {
        return Ok(None);
    };
    let tol = ops.solver().approx_tol_3d;
    let (centre, radius) = (blend.point, blend.radius);
    for t in tsects {
        ops.setup_offset_values(t, None)?;
        let c = eval_offset(k, ops.solver_mut(), 0, t.uv_pos(SrfIndex::First))?;
        if c.distance(centre) > tol {
            return Ok(None);
        }
    }
    let index = if ring == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    };
    let surface = ops
        .solver()
        .surface(ring)?
        .ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::InputMissing(BlendInput::SupportSurface { rail: ring }),
            )
        })?
        .surface
        .base_surface();
    let mut feet = [Vec3::ZERO; 2];
    for (foot, t) in feet.iter_mut().zip([first, last]) {
        *foot = surface.evaluate_point(k, t.uv_pos(index))? - centre;
        if (foot.length() - radius).abs() > tol {
            return Ok(None);
        }
    }
    let [e0, e1] = feet;
    // One point or opposite within the tolerance (the cross product is the radius squared
    // times the sine of their angle, a chord of the radius times that angle): a round along
    // a whole closed edge starts and ends at its seam, its feet there a rounding apart, and
    // the arc between them is no evidence of a ball lying on the face (#20411)
    let normal = e0.cross(e1);
    if normal.length() <= radius * tol {
        return Ok(None);
    }
    let Ok(axis) = normal.unitize() else {
        return Ok(None);
    };
    let (Ok(x), Ok(y)) = (e0.unitize(), axis.cross(e0).unitize()) else {
        return Ok(None);
    };
    let turn = det::atan2(e1.dot(y), e1.dot(x));
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for i in 1..STEPS {
        let a = turn * f64::from(i) / f64::from(STEPS);
        let p = centre + (x * det::cos(a) + y * det::sin(a)) * radius;
        let dropped =
            surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
        if !dropped.success {
            return Ok(None);
        }
        let (q, n) = point_and_normal(k, surface, dropped.result_uv)?;
        if q.distance(p) > tol || n.dot(p - centre).abs() < radius * (1.0 - EFF_ZERO_SQRT) {
            return Ok(None);
        }
    }
    Ok(Some(axis))
}

/// `SmFilletSolver::CalcExactFilletGeom(crBlend, rTsectPnts, pFG, bRecalc, rbBuilt)`: the
/// exact surface of a constant round by its class, stored in `fillet_geom` (`None`: the
/// solver's first fillet geometry) of `pseudo` with its rails; `recalc` is the surface
/// rebuilt through refined points (`SmFilletGeom::ReCalcFilletGeom`). Returns whether it
/// was built (`false`: the round is traced).
///
/// A line spine is the cylinder about it (a chamfer on one, or one whose trace ends at one
/// centre, is traced); a circle the section turned about the common axis; a point the
/// ball's piece between two contact circles (not rebuilt on a recalc), or with one face's
/// offset collapsed and the other's not, the ball's triangle (solidcore #2403, rebuilt).
///
/// A geometry built here is marked [`FilletGeom::exact_class`](crate::blend::fillet_geom::p1::FilletGeom::exact_class)
/// (not upstream, #2489).
///
/// # Errors
///
/// Those of the builders (a failure in them is an error, not a trace), of
/// `SetupOffsetValues` and the evaluations.
#[allow(clippy::too_many_arguments)]
pub fn calc_exact_fillet_geom(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &Brep,
    pseudo: &mut FilletBrep,
    blend: &ExactBlend,
    tsects: &[TsectPnt],
    fillet_geom: Option<FilletGeomId>,
    recalc: bool,
) -> Result<bool> {
    let built = exact_fillet_geom_of_class(ops, k, b, pseudo, blend, tsects, fillet_geom, recalc)?;
    if built {
        let g = match fillet_geom {
            Some(g) => g,
            None => ops.solver().first_fillet_geom()?,
        };
        pseudo.geom_mut(g)?.exact_class = true;
        keep_definition(ops, k, pseudo, blend, fillet_geom)?;
    }
    Ok(built)
}

/// Not the fork (#2485): the round just built by its
/// exact class keeps its definition on its surface ([`ExactRound`]): its supports (the
/// faces the class was read off), the ball's radius, the ball's circle as its section and
/// the centre line as its leader. Its net is its exact surface, re-certified at once
/// ([`ExactRound::recertify`]: the class read again from the supports, the net on the
/// class's surface). A chamfer of the circle class keeps the chord ([`keep_circle_chord`]);
/// another chamfer keeps none here.
///
/// # Errors
///
/// Those of the re-certification (a class's surface not exact is refused, not kept with a
/// bound it does not have); `SM_ERR_NULL_POINTER` for a solver without its offset surfaces;
/// those of copying the supports.
fn keep_definition(
    ops: &dyn FilletSolverOps,
    k: &Kernel,
    pseudo: &mut FilletBrep,
    blend: &ExactBlend,
    fillet_geom: Option<FilletGeomId>,
) -> Result<()> {
    use crate::curve::curve::CurveKind;
    let (Some(class), Some(inputs)) = (ExactClass::of_spine(blend.spine), blend.inputs) else {
        return Ok(());
    };
    let s = ops.solver();
    let generator = s.fsg.as_ref().map(
        crate::blend::fillet_solver::p1::FilletSurfaceGenerator::fillet_surface_generator_type,
    );
    if generator == Some(FilletSurfaceGeneratorType::Linear) && class == ExactClass::Circle {
        return keep_circle_chord(ops, k, pseudo, blend, inputs, fillet_geom);
    }
    if generator != Some(FilletSurfaceGeneratorType::Circular) {
        return Ok(());
    }
    let g = match fillet_geom {
        Some(g) => g,
        None => s.first_fillet_geom()?,
    };
    let leader = match pseudo
        .geom(g)?
        .center_line_curve
        .as_ref()
        .map(crate::curve::curve::Curve::kind)
    {
        Some(CurveKind::BSpline(c)) => Some(c),
        Some(CurveKind::Line(c)) => Some(c.base()),
        Some(CurveKind::Ellipse(c)) => Some(c.base()),
        _ => None,
    };
    let round = ExactRound::create(
        k,
        class,
        [
            s.surface(0)?
                .ok_or_else(|| {
                    SolidError::blend(
                        OP,
                        BlendFailure::InputMissing(BlendInput::SupportSurface { rail: 0 }),
                    )
                })?
                .surface
                .base_surface(),
            s.surface(1)?
                .ok_or_else(|| {
                    SolidError::blend(
                        OP,
                        BlendFailure::InputMissing(BlendInput::SupportSurface { rail: 1 }),
                    )
                })?
                .surface
                .base_surface(),
        ],
        blend.radius,
        leader,
        inputs,
    )?;
    let Some(surface) = pseudo.geom_mut(g)?.fillet_surface_mut(None)? else {
        return Err(Failure::new(
            OP,
            BlendFailure::Defect {
                why: "the fillet geometry has no surface though the exact build that just \
                      succeeded stored one in it",
            },
        )
        .with_status(SM_ERR_NULL_POINTER)
        .into_error());
    };
    // The round keeps its definition only where it is proved; a net the certificate refuses
    // refuses the fillet (definitions-and-certificates.md §7.1, §7.4), never kept bare.
    round.recertify(k, surface)?;
    surface.set_exact_round(Some(round));
    Ok(())
}

/// Not the fork (#17875): a chamfer of the circle class keeps its definition, the chord
/// ([`ExactRound::chord`], order 0) of the solver's sizes on the faces the class was read
/// off, on the net [`FilletSolver::calc_circle_spine_fillet_geom`] turned: a cone (to its
/// apex for a cylinder chamfered by its radius), a cylinder for feet at one radius, an
/// annulus for feet at one height. The sizes are the solver's, which must give the class's
/// offsets; a solver without sizes takes the offsets' own at the wedge between the faces'
/// normals at the feet ([`circle_chord_feet`]). As a round's, the definition is kept only
/// where proved: a net the certificate refuses refuses the fillet, never kept bare.
///
/// # Errors
///
/// `InvalidInput` for a class with no feet or no wedge at them, and for the solver's sizes
/// that do not give its offsets; `SM_ERR_NULL_POINTER` for a solver without its offset
/// surfaces or a fillet geometry without the surface the build stored; those of reading the
/// fillet geometry, copying the supports, the sizes and the re-certification.
fn keep_circle_chord(
    ops: &dyn FilletSolverOps,
    k: &Kernel,
    pseudo: &mut FilletBrep,
    blend: &ExactBlend,
    inputs: ClassInputs,
    fillet_geom: Option<FilletGeomId>,
) -> Result<()> {
    use crate::surface::procedural_blend::chamfer::{ChamferDefinition, StationSize};
    let refused = |why| SolidError::invalid_input(OP_CIRCLE_CHORD, why);
    let (spine, feet) =
        circle_chord_feet(blend).ok_or_else(|| refused("the class gives the chamfer no feet"))?;
    let mut inputs = inputs;
    let offsets = inputs.offsets.map(f64::abs);
    let feet_wedge = || -> Result<f64> {
        // each face's unit normal at its foot towards the spine, in the half-plane
        let mut inward = [Point2::new(0.0, 0.0); 2];
        for (n, f) in inward.iter_mut().zip(feet) {
            let (x, y) = (spine.x - f.x, spine.y - f.y);
            let l = det::hypot(x, y);
            if l.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                return Err(refused("a foot is the spine: no wedge"));
            }
            *n = Point2::new(x / l, y / l);
        }
        let [n0, n1] = inward;
        Ok(core::f64::consts::PI - det::acos((n0.x * n1.x + n0.y * n1.y).clamp(-1.0, 1.0)))
    };
    let s = ops.solver();
    let chamfer = match s.chamfer {
        Some(c) if c.station_size().is_some() => {
            // A station-wise chamfer (equal setbacks or two) solves its offsets at the feet's
            // own tangent-plane wedge, which on curved supports differs from the edge's
            // reference wedge stored on `c`. Re-evaluate `c.size` at the circle's constant
            // feet wedge and verify the solved offsets match it within tolerance.
            let wedge = if matches!(c.station_size(), Some(StationSize::Angle(_))) {
                circle_chord_wedge(blend)
                    .ok_or_else(|| refused("the class gives the chamfer's feet no wedge"))?
            } else {
                feet_wedge()?
            };
            let local = c.at_wedge(wedge)?;
            if !local.holds(offsets) {
                // (lengths: the offset an angle's own face has is 0 or negative at a low angle)
                let own = local.offsets()?.map(f64::abs);
                if own.iter().zip(offsets).any(|(a, b)| {
                    !matches!(
                        (a - b).abs().partial_cmp(&inputs.tol),
                        Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
                    )
                }) {
                    return Err(refused("the chamfer's sizes are not its solver's offsets"));
                }
                for (o, a) in inputs.offsets.iter_mut().zip(own) {
                    *o = o.signum() * a;
                }
            }
            local
        }
        Some(c) if c.holds(offsets) => c,
        // (the class's offsets are measured on the offset faces, to the solver's tolerance,
        // not to rounding: sizes within the class's tolerance of them are the solver's, and
        // the definition is read with their own offsets)
        Some(c) => {
            let own = c.offsets()?;
            if own.iter().zip(offsets).any(|(a, b)| {
                !matches!(
                    (a - b).abs().partial_cmp(&inputs.tol),
                    Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
                )
            }) {
                return Err(refused("the chamfer's sizes are not its solver's offsets"));
            }
            for (o, a) in inputs.offsets.iter_mut().zip(own) {
                *o = o.signum() * a;
            }
            c
        }
        None => ChamferDefinition::of_offsets(offsets, feet_wedge()?)?,
    };
    let support = |rail: usize| -> Result<&Surface> {
        Ok(s.surface(rail)?
            .ok_or_else(|| {
                SolidError::blend(
                    OP,
                    BlendFailure::InputMissing(BlendInput::SupportSurface { rail }),
                )
            })?
            .surface
            .base_surface())
    };
    let round = ExactRound::chord(k, [support(0)?, support(1)?], chamfer, None, inputs)?;
    let g = match fillet_geom {
        Some(g) => g,
        None => s.first_fillet_geom()?,
    };
    let Some(surface) = pseudo.geom_mut(g)?.fillet_surface_mut(None)? else {
        return Err(Failure::new(
            OP,
            BlendFailure::Defect {
                why: "the fillet geometry has no surface though the exact build that just \
                      succeeded stored one in it",
            },
        )
        .with_status(SM_ERR_NULL_POINTER)
        .into_error());
    };
    round.recertify(k, surface)?;
    surface.set_exact_round(Some(round));
    Ok(())
}

const OP_CIRCLE_CHORD: &str = "blend::fillet_exact::keep_circle_chord";

/// `m_pFSG->GetFilletSurfaceGeneratorType()`: the solver's surface generator's type, `None`
/// with no generator (read only by the line, circle and point arms; a classified round has
/// one).
fn generator_type(ops: &dyn FilletSolverOps) -> Option<FilletSurfaceGeneratorType> {
    ops.solver()
        .fsg
        .as_ref()
        .map(crate::blend::fillet_solver::p1::FilletSurfaceGenerator::fillet_surface_generator_type)
}

/// [`calc_exact_fillet_geom`]'s build by the class (`CalcExactFilletGeom`), without the
/// definition kept.
#[allow(clippy::too_many_arguments)]
fn exact_fillet_geom_of_class(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    b: &Brep,
    pseudo: &mut FilletBrep,
    blend: &ExactBlend,
    tsects: &[TsectPnt],
    fillet_geom: Option<FilletGeomId>,
    recalc: bool,
) -> Result<bool> {
    use crate::blend::fillet_solver::p2::eval_offset;
    let (Some(first), Some(last)) = (tsects.first(), tsects.last()) else {
        return Ok(false);
    };
    let conic = generator_type(ops) == Some(FilletSurfaceGeneratorType::Conic);
    if conic {
        // Setbacks along the faces and along their section rays coincide when both supports
        // are straight in the section plane: two planes on a line, and on a circle a plane
        // with a cylinder or a cone around the circle's axis (#15243). On a circle a sphere
        // about a point of the axis bends in the section (its meridian), but its section is
        // still exact all along the edge: where the preparation's offsets are those whose feet
        // are the sizes asked along its curve (`chamfer_section`, `chamfer_on_curves`), the
        // conic from rail to rail, tangent to each face at its foot, is the one asked there
        // too. Offsets read on the straight section (a chain that keeps its straight sections)
        // would make another conic: those keep the gate as it was.
        let supports = blend.faces.map(|face| face.kind);
        let straight = matches!(
            (blend.spine, supports),
            (BlendSpine::Line, [QuadricKind::Plane, QuadricKind::Plane])
                | (
                    BlendSpine::Circle,
                    [
                        QuadricKind::Plane,
                        QuadricKind::Cylinder | QuadricKind::Cone
                    ] | [
                        QuadricKind::Cylinder | QuadricKind::Cone,
                        QuadricKind::Plane
                    ]
                )
        );
        let on_a_turn = |kind: QuadricKind| {
            matches!(
                kind,
                QuadricKind::Plane
                    | QuadricKind::Cylinder
                    | QuadricKind::Cone
                    | QuadricKind::Sphere
            )
        };
        let on_curves = blend.spine == BlendSpine::Circle
            && supports.contains(&QuadricKind::Sphere)
            && supports.iter().all(|&kind| on_a_turn(kind))
            && ops.solver().chamfer_on_curves;
        let supported = straight || on_curves;
        if !supported {
            return Ok(false);
        }
    }
    match blend.spine {
        BlendSpine::Line => {
            let generator = generator_type(ops).ok_or_else(|| {
                SolidError::blend(OP, BlendFailure::InputMissing(BlendInput::SurfaceGenerator))
            })?;
            if generator != FilletSurfaceGeneratorType::Circular
                && generator != FilletSurfaceGeneratorType::Linear
                && !conic
            {
                return Ok(false);
            }
            // the trace's ends at one centre (the corners at its ends take the whole edge):
            // there is no cylinder along it, and the trace's handling of such a round stands
            let mut c = [Point3::ZERO; 2];
            for (ci, t) in c.iter_mut().zip([first, last]) {
                ops.setup_offset_values(t, None)?;
                *ci = eval_offset(k, ops.solver_mut(), 0, t.uv_pos(SrfIndex::First))?;
            }
            if c[0].distance(c[1]) <= EFF_ZERO_SQRT * 1.0_f64.max(blend.radius) {
                return Ok(false);
            }
            if generator == FilletSurfaceGeneratorType::Linear || conic {
                // a two-offset blend on a straight spine: its rails are lines along the spine, so
                // the section from rail to rail sweeps a plane, built exactly from the
                // stations at the trace's ends and run on as far as the round's cylinder
                // (#22797: no trace, whose domains end short of a mitre past a short edge)
                return FilletSolver::calc_line_spine_two_offset_geom(
                    ops,
                    k,
                    b,
                    pseudo,
                    blend,
                    tsects,
                    fillet_geom,
                );
            }
            FilletSolver::calc_line_spine_fillet_geom(
                ops,
                k,
                b,
                pseudo,
                blend,
                tsects,
                fillet_geom,
            )?;
            Ok(true)
        }
        BlendSpine::Circle => {
            // not the fork: a linear section's revolution stays behind WR-421's flag
            if generator_type(ops).ok_or_else(|| {
                SolidError::blend(OP, BlendFailure::InputMissing(BlendInput::SurfaceGenerator))
            })? == FilletSurfaceGeneratorType::Linear
                && !k.fixes.fillet_chamfer_cone_on_arc
            {
                return Ok(false);
            }
            FilletSolver::calc_circle_spine_fillet_geom(
                ops,
                k,
                b,
                pseudo,
                blend,
                tsects,
                fillet_geom,
            )?;
            Ok(true)
        }
        BlendSpine::Point => {
            // A point class describes the rolling ball, not a straight section between
            // its contacts. The spherical builders cannot construct that chamfer.
            if generator_type(ops).ok_or_else(|| {
                SolidError::blend(OP, BlendFailure::InputMissing(BlendInput::SurfaceGenerator))
            })? != FilletSurfaceGeneratorType::Circular
            {
                return Ok(false);
            }
            // (solidcore #2403) one face's offset collapsed onto a line or circle, the other a
            // surface: the ball touches the one along a circle and the other at a point, and
            // its piece is the ball's triangle, rebuilt on a recalc from its new ends
            let collapsed =
                |q: &BlendQuadric| matches!(q.kind, QuadricKind::Line | QuadricKind::Circle);
            if collapsed(&blend.offsets[0]) != collapsed(&blend.offsets[1]) {
                // (solidcore #2652) a face of no natural quadric: the ball's piece only where
                // its geometry says so, its contact arc's axis then the collapsed offset's
                let mut blend = *blend;
                if let Some(ring) = blend.faces.iter().position(|f| f.kind == QuadricKind::None) {
                    let Some(axis) = ball_on_face_along_arc(ops, k, &blend, ring, tsects)? else {
                        return Ok(false);
                    };
                    if let Some(o) = blend.offsets.get_mut(ring) {
                        o.dir = axis;
                    }
                }
                FilletSolver::calc_ball_triangle_fillet_geom(
                    ops,
                    k,
                    pseudo,
                    &blend,
                    tsects,
                    fillet_geom,
                )?;
                return Ok(true);
            }
            if recalc {
                return Ok(false);
            }
            FilletSolver::calc_sphere_fillet_geom(
                ops,
                k,
                b,
                pseudo,
                tsects,
                fillet_geom,
                Some(blend.point),
            )?;
            Ok(true)
        }
        // tangency-labs/smlib@0061c41 (conic) and 1b5f1e7 (conic pair): the exact
        // rational surface of the ball's arcs
        BlendSpine::Conic | BlendSpine::ConicPair => {
            spine_geom::calc_rational_spine_fillet_geom(
                ops,
                k,
                b,
                pseudo,
                blend,
                tsects,
                fillet_geom,
            )?;
            Ok(true)
        }
        // tangency-labs/smlib@dda3b5d: faces touching at one point, exact on their nodal
        // quartic
        BlendSpine::NodalQuartic => {
            // A round that runs into the node ends there tangentially: its contacts merge,
            // the end event of the trace (the tangent end), which takes the traced round
            // only. Such a round is traced until that event takes the exact one.
            let tol = b.tolerance();
            for t in [first, last] {
                ops.setup_offset_values(t, None)?;
                let centre = eval_offset(k, ops.solver_mut(), 0, t.uv_pos(SrfIndex::First))?;
                if centre.distance(blend.point) <= tol {
                    return Ok(false);
                }
            }
            spine_geom::calc_rational_spine_fillet_geom(
                ops,
                k,
                b,
                pseudo,
                blend,
                tsects,
                fillet_geom,
            )?;
            Ok(true)
        }
        BlendSpine::Traced => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cylinder R 10, 20 high, its top rim rounded 2 (a round of the circle class): the
    /// round's net, without its definition, and the definition.
    fn kept_round() -> (Kernel, Surface, ExactRound) {
        use crate::blend::fillet_executive::session::FilletSession;
        use crate::kernel::UpstreamFixes;
        use crate::surface::procedural_blend::BlendRef;
        use crate::topology::face::p2 as face;
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            20.0,
        )
        .unwrap();
        // the top rim: the edge through (10, 0, 20)
        let rim = *b
            .edge_list()
            .iter()
            .min_by(|&&x, &&y| {
                let d = |e| {
                    crate::query::api_queries::edge_closest_point(
                        &k,
                        &b,
                        e,
                        Point3::new(10.0, 0.0, 20.0),
                    )
                    .unwrap()
                    .closest
                    .distance
                        + crate::query::api_queries::edge_closest_point(
                            &k,
                            &b,
                            e,
                            Point3::new(-10.0, 0.0, 20.0),
                        )
                        .unwrap()
                        .closest
                        .distance
                };
                d(x).total_cmp(&d(y))
            })
            .unwrap();
        {
            let mut s = FilletSession::new(&mut k, &mut b).unwrap();
            s.prepare_constant_radius_edges(&mut k, &[rim], 2.0, 1, 1, 1.0)
                .unwrap();
            s.do_fillet(&mut k).unwrap();
        }
        for &f in b.face_list() {
            let s = face::surface(&b, f).unwrap().unwrap();
            if let Some(BlendRef::Exact { round, .. }) = s.procedural_blend() {
                assert_eq!(round.class, ExactClass::Circle);
                let round = round.clone();
                let mut net = s.clone();
                net.set_exact_round(None);
                return (k, net, round);
            }
        }
        panic!("no face keeps an exact definition");
    }

    /// `net` moved `by` along every axis: its own axis is along one, the others take it off
    /// the class.
    fn moved(k: &Kernel, net: &Surface, by: f64) -> Surface {
        let mut net = net.clone();
        let shift = crate::geom::axis2_placement::Axis2Placement::new(
            Point3::new(by, by, by),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        net.transform(k, &shift, None).unwrap();
        net
    }

    /// #17875: a cylinder r 10 x 10 chamfered by its radius keeps the chord of the circle
    /// class on its cone to the apex: the net as built and a cone of its own made to the
    /// same apex and rim certify; the net moved by (1, 1, 1) 1e-3, and the chord given a
    /// sagitta, are refused.
    #[test]
    fn a_chamfer_round_a_circle_is_certified_on_its_cone_only() {
        use crate::surface::procedural_blend::BlendRef;
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            10.0,
        )
        .unwrap();
        let rim = *b
            .edge_list()
            .iter()
            .min_by(|&&x, &&y| {
                let d = |e| {
                    crate::query::api_queries::edge_closest_point(
                        &k,
                        &b,
                        e,
                        Point3::new(0.0, 10.0, 10.0),
                    )
                    .unwrap()
                    .closest
                    .distance
                };
                d(x).total_cmp(&d(y))
            })
            .unwrap();
        crate::blend::fillet_executive::api::fillet_edges(&mut k, &mut b, &[rim], 10.0, 0, 1, 1.0)
            .unwrap();
        let (net, round) = b
            .face_list()
            .iter()
            .find_map(|&f| {
                let s = b.face(f).ok()?.surface.as_ref()?;
                match s.procedural_blend() {
                    Some(BlendRef::Exact { round, .. }) if round.class() == ExactClass::Chord => {
                        Some((s.clone(), round.clone()))
                    }
                    _ => None,
                }
            })
            .expect("the chamfer keeps the chord");
        round.recertify(&k, &net).unwrap();
        let own = Surface::from(
            crate::primitive::api_primitives::create_cone_surface(
                &k,
                Point3::new(0.0, 0.0, 0.0),
                10.0,
                0.0,
                10.0,
            )
            .unwrap(),
        );
        round.recertify(&k, &own).unwrap();
        assert!(round.recertify(&k, &moved(&k, &net, 1e-3)).is_err());
        let bulged = round.clone().with_sagitta(0.5).unwrap();
        assert!(bulged.recertify(&k, &net).is_err());
    }

    /// A circle-class round's definition is the torus its net is on, a stated distance from
    /// the supports' class torus within the tolerance the class was read at (2e-5 here): the
    /// net as built is at 0, the net moved by (1, 1, 1) 1e-7 is at sqrt 3 1e-7, and the net
    /// moved by (1, 1, 1) 1e-3 is refused.
    #[test]
    fn a_circle_rounds_net_is_certified_on_its_own_torus_near_the_class() {
        let (k, net, round) = kept_round();
        assert_eq!(round.recertify(&k, &net).unwrap(), 0.0);
        assert!(round.supports_distance(&k, &net).unwrap() < 1e-12);
        let near = moved(&k, &net, 1e-7);
        assert_eq!(round.recertify(&k, &near).unwrap(), 0.0);
        let d = round.supports_distance(&k, &near).unwrap();
        assert!((d - 3.0_f64.sqrt() * 1e-7).abs() < 1e-12, "{d}");
        let far = moved(&k, &net, 1e-3);
        let refused = round.recertify(&k, &far);
        assert!(
            matches!(refused, Err(SolidError::InvalidInput { .. })),
            "{refused:?}"
        );
    }

    /// #29930: a near-full rim fillet on an R = 10 cylinder (r = 9.99999, leaving a 1e-5
    /// flat on top, and r = 9.999995 within `inputs.tol = 1e-5`) keeps the exact positive
    /// remaining cylinder offset radius in its circle-class torus instead of collapsing
    /// `major` to 0, so `supports_distance` stays at rounding level before and after any
    /// rigid rotation (quarter turn about Z, quarter turn about X, and general rotation),
    /// while a full r = 10.0 round still certifies at `major = 0`.
    #[test]
    fn near_full_rim_round_certifies_before_and_after_rotation() {
        use crate::blend::fillet_executive::session::FilletSession;
        use crate::surface::procedural_blend::BlendRef;
        use crate::topology::face;

        let rot_z = crate::geom::axis2_placement::Axis2Placement::new(
            Point3::ZERO,
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
        );
        let rot_x = crate::geom::axis2_placement::Axis2Placement::new(
            Point3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let gen_x = Vec3::new(0.36, 0.48, -0.8).unitize().unwrap();
        let gen_y = Vec3::new(-0.8, 0.6, 0.0).unitize().unwrap();
        let rot_gen = crate::geom::axis2_placement::Axis2Placement::new(
            Point3::new(5.0, -7.0, 3.0),
            gen_x,
            gen_y,
        );

        for (r, expected_faces) in [
            (9.9999_f64, 4_usize),
            (9.99999_f64, 3_usize),
            (9.999995_f64, 3_usize),
            (10.0_f64, 3_usize),
        ] {
            let mut k = Kernel {
                fixes: crate::kernel::UpstreamFixes::all(),
                ..Kernel::default()
            };
            let mut b = crate::primitive::api_primitives::create_cylinder(
                &mut k,
                Point3::new(0.0, 0.0, 0.0),
                10.0,
                30.0,
            )
            .unwrap();
            let rim = *b
                .edge_list()
                .iter()
                .min_by(|&&x, &&y| {
                    let d = |e| {
                        crate::query::api_queries::edge_closest_point(
                            &k,
                            &b,
                            e,
                            Point3::new(6.0, 8.0, 30.0),
                        )
                        .unwrap()
                        .closest
                        .distance
                    };
                    d(x).total_cmp(&d(y))
                })
                .unwrap();
            {
                let mut s = FilletSession::new(&mut k, &mut b).unwrap();
                s.prepare_constant_radius_edges(&mut k, &[rim], r, 1, 1, 1.0)
                    .unwrap();
                s.do_fillet(&mut k).unwrap();
            }
            assert_eq!(
                b.face_list().len(),
                expected_faces,
                "r={r}: unexpected face count"
            );
            let surf = b
                .face_list()
                .iter()
                .find_map(|&f| {
                    let s = face::surface(&b, f).ok()??;
                    matches!(
                        s.procedural_blend(),
                        Some(BlendRef::Exact { round, .. }) if round.class == ExactClass::Circle
                    )
                    .then(|| s.clone())
                })
                .expect("circle-class round face");
            let Some(BlendRef::Exact { round, .. }) = surf.procedural_blend() else {
                unreachable!()
            };
            let d0 = round.supports_distance(&k, &surf).unwrap();
            assert!(d0 < 1e-11, "r={r}: unrotated supports_distance {d0:e}");
            assert_eq!(round.recertify(&k, &surf).unwrap(), 0.0);

            for (label, place) in [("rot_z", &rot_z), ("rot_x", &rot_x), ("rot_gen", &rot_gen)] {
                let mut moved = surf.clone();
                moved.transform(&k, place, None).unwrap();
                let Some(BlendRef::Exact { round: mr, .. }) = moved.procedural_blend() else {
                    panic!("r={r} {label}: lost exact round after transform");
                };
                let dm = mr.supports_distance(&k, &moved).unwrap();
                assert!(dm < 1e-11, "r={r} {label}: supports_distance {dm:e}");
                assert_eq!(mr.recertify(&k, &moved).unwrap(), 0.0);
            }
        }
    }

    fn plane(point: Point3, normal: Vec3) -> BlendQuadric {
        BlendQuadric {
            kind: QuadricKind::Plane,
            point,
            dir: normal,
            ..BlendQuadric::default()
        }
    }

    fn cylinder(point: Point3, axis: Vec3, radius: f64, side: f64) -> BlendQuadric {
        BlendQuadric {
            kind: QuadricKind::Cylinder,
            point,
            dir: axis,
            radius,
            side,
            ..BlendQuadric::default()
        }
    }

    fn classify(a: BlendQuadric, b: BlendQuadric, r: f64, centre: Point3) -> ExactBlend {
        let mut e = ExactBlend {
            offsets: [a, b],
            radius: r,
            ..ExactBlend::default()
        };
        classify_blend_spine(centre, 1e-7, &mut e);
        e
    }

    #[test]
    fn two_planes_meet_in_a_line() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let e = classify(
            plane(Point3::ZERO, x),
            plane(Point3::ZERO, z),
            1.0,
            Point3::ZERO,
        );
        assert_eq!(e.spine, BlendSpine::Line);
        // parallel planes: no spine
        let e = classify(plane(Point3::ZERO, z), plane(z, z), 1.0, Point3::ZERO);
        assert_eq!(e.spine, BlendSpine::Traced);
    }

    #[test]
    fn plane_and_cylinder_by_angle() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let c = cylinder(Point3::ZERO, z, 3.0, 1.0);
        // square to the axis: circle about it
        let e = classify(
            plane(Point3::new(0.0, 0.0, 1.0), z),
            c,
            1.0,
            Point3::new(3.0, 0.0, 1.0),
        );
        assert_eq!(e.spine, BlendSpine::Circle);
        assert_eq!(e.dir, z);
        // parallel to the axis: a line
        let e = classify(
            plane(Point3::new(4.0, 0.0, 0.0), x),
            c,
            1.0,
            Point3::new(4.0, 0.0, 0.0),
        );
        assert_eq!(e.spine, BlendSpine::Line);
        // oblique: a conic
        let n = Vec3::new(1.0, 0.0, 1.0).unitize().unwrap();
        let e = classify(plane(Point3::ZERO, n), c, 1.0, Point3::new(3.0, 0.0, -3.0));
        assert_eq!(e.spine, BlendSpine::Conic);
    }

    /// The class of a round of radius 1 between the wall of a rod, `foot` wide at its foot and 90
    /// high along `axis`, leaning out by `lean`, and its top, off square by `off`, read from the two
    /// surfaces; and the ball's centre and circle for a square top, in closed form: the centre
    /// `1` under the top and `(1 + sin a) / cos a` in from the rim.
    fn rod_rim(foot: f64, axis: Vec3, lean: f64, off: f64) -> (ExactBlend, Point3, f64) {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let (height, ball, tol) = (90.0, 1.0, 1e-5);
        let x = Vec3::new(0.0, 1.0, 0.0);
        let y = axis.cross(x);
        let wall = Surface::from(
            Cone::create_canonical_with_semi_angle(
                &k,
                &Axis2Placement::new(Point3::ZERO, x, y),
                foot,
                lean.to_degrees(),
                Some(height),
                false,
                false,
            )
            .unwrap(),
        );
        let up = (axis + x * off).unitize().unwrap();
        let across = y.cross(up).unitize().unwrap();
        let top = Surface::from(
            Plane::create_canonical(&Axis2Placement::new(
                axis * height,
                across,
                up.cross(across),
            ))
            .unwrap(),
        );
        let uv = [&top, &wall].map(|s| s.natural_uv_domain_with_nurb(&k).unwrap().mid());
        let faces = [
            BlendQuadric::from_surface(&k, &top, uv[0], tol).unwrap(),
            BlendQuadric::from_surface(&k, &wall, uv[1], tol).unwrap(),
        ];
        assert_eq!(faces[0].kind, QuadricKind::Plane);
        assert_eq!(faces[1].kind, QuadricKind::Cone, "lean {lean:e}");
        let (sin, cos) = det::sin_cos(lean);
        let major = foot + height * sin / cos - ball * (1.0 + sin) / cos;
        let middle = axis * (height - ball);
        let inputs = ClassInputs {
            uv,
            offsets: [
                -ball * faces[0].dir.dot(axis).signum(),
                -ball * faces[1].side,
            ],
            centre: middle + x * major,
            tol,
            ball_on_collapsed: true,
            radii_can_change: false,
        };
        (classify_faces(faces, &inputs), middle, major)
    }

    /// #39425: only a wall that leans by a hair, or whose apex is too far off to be judged from, is
    /// read from its axis beside the round. A wall of a real taper is read from its apex, as it was
    /// before: read from beside, its rounds changed in their last digits, the crease between two of
    /// them was traced with other stations, and a chamfer up that crease that had built was refused.
    #[test]
    fn a_wall_of_a_real_taper_is_read_from_its_apex() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let level = |foot: f64, lean: f64| {
            let (blend, ..) = rod_rim(foot, up, lean, 0.0);
            let cones = blend.offsets.into_iter().chain(blend.faces);
            let mut read: Vec<bool> = cones
                .filter(|q| q.kind == QuadricKind::Cone)
                .map(|q| q.level.is_some())
                .collect();
            read.dedup();
            assert_eq!(read.len(), 1, "foot {foot}, lean {lean:e}");
            read[0]
        };
        for (foot, lean) in [
            (25.0, 1.1e-9),
            (25.0, 1.5e-7),
            (1000.0, 1.2e-8),
            (1000.0, 1e-7),
        ] {
            assert!(level(foot, lean), "foot {foot}, lean {lean:e}");
        }
        for foot in [5.0, 25.0, 1000.0] {
            for lean in [1e-5, 1e-4, 1.0_f64.to_radians(), 7.0_f64.to_radians(), 0.35] {
                assert!(!level(foot, lean), "foot {foot}, lean {lean:e}");
            }
        }
    }

    /// #39425: a revolved rod's wall that leans by 1e-9 is a cone whose apex is 2.5e10 mm away.
    /// Whether its flat end is square to it was judged over that distance, where the tolerance is
    /// less than the rounding of two directions, and the circle's torus was worked out from that
    /// apex. Judged over the round, it is a circle's, its torus the closed form's to rounding,
    /// or as far off as the end leans over the rim. An end leaning past the tolerance is not, and
    /// a wider cone is judged as before.
    #[test]
    fn a_wall_leaning_a_hair_has_a_circle_at_its_square_end() {
        use crate::blend::fillet_exact::class::circle_as_conic;
        use crate::surface::implicit::{ClassSurface, Implicit, LeaderMap};
        for axis in [Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.6, 0.0, 0.8)] {
            for lean in [1.1e-9, 1.4e-9, 5e-9, 3e-8, 1.5e-7] {
                for off in [0.0, 5e-16, 3e-9, 1.5e-7] {
                    let (blend, middle, want) = rod_rim(25.0, axis, lean, off);
                    let what = format!("axis {axis:?}, lean {lean:e}, end off {off:e}");
                    assert_eq!(blend.spine, BlendSpine::Circle, "{what}");
                    let Some(ClassSurface::Implicit(Implicit::Torus { centre, major, .. })) =
                        class_surface(&blend, None, &LeaderMap::default())
                    else {
                        panic!("{what}: no torus");
                    };
                    assert!((major - want).abs() < 1e-9, "{what}: {major} for {want}");
                    let apart = centre.distance(middle);
                    assert!(apart < 1e-9 + 30.0 * off, "{what}: {apart:e} off");
                    // the same faces hold a conic built and saved before
                    assert_eq!(circle_as_conic(blend).spine, BlendSpine::Conic, "{what}");
                }
                let (blend, ..) = rod_rim(25.0, axis, lean, 1e-6);
                assert_eq!(blend.spine, BlendSpine::Conic, "{axis:?}, lean {lean:e}");
            }
            for lean in [1e-4, 0.0175, 0.35] {
                let (blend, ..) = rod_rim(25.0, axis, lean, 0.0);
                assert_eq!(blend.spine, BlendSpine::Circle, "{axis:?}, lean {lean:e}");
                // the tolerance over the way to the apex, (24 + 90 lean) / sin(lean)
                let from_apex = 1e-5 * lean / (25.0 + 90.0 * lean);
                let (blend, ..) = rod_rim(25.0, axis, lean, 2.0 * from_apex);
                assert_eq!(blend.spine, BlendSpine::Conic, "{axis:?}, lean {lean:e}");
            }
            // a disc 1 m in radius: its wall leans by more than the tolerance over the round, and
            // over the way to its apex the tolerance is less than two directions round to
            for lean in [1.2e-8, 3e-8, 1e-7] {
                for off in [0.0, 5e-16] {
                    let (blend, middle, want) = rod_rim(1000.0, axis, lean, off);
                    let what = format!("disc, axis {axis:?}, lean {lean:e}, end off {off:e}");
                    assert_eq!(blend.spine, BlendSpine::Circle, "{what}");
                    let Some(ClassSurface::Implicit(Implicit::Torus { centre, major, .. })) =
                        class_surface(&blend, None, &LeaderMap::default())
                    else {
                        panic!("{what}: no torus");
                    };
                    assert!((major - want).abs() < 1e-9, "{what}: {major} for {want}");
                    assert!(centre.distance(middle) < 1e-9, "{what}");
                }
                let (blend, ..) = rod_rim(1000.0, axis, lean, 1e-12);
                assert_eq!(
                    blend.spine,
                    BlendSpine::Conic,
                    "disc, {axis:?}, lean {lean:e}"
                );
            }
        }
    }

    #[test]
    fn a_circle_spine_beyond_its_support_axis_keeps_its_signed_meridian() {
        use crate::surface::implicit::{ClassSurface, Implicit, LeaderMap};
        for (axis, radial) in [
            (Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(0.6, 0.0, 0.8), Vec3::new(0.8, 0.0, -0.6)),
        ] {
            for scale in [1.0, 0.5] {
                let side = cylinder(Point3::ZERO, axis, 5.0 * scale, 1.0);
                let tip = BlendQuadric {
                    kind: QuadricKind::Cone,
                    point: axis * (22.0 * scale),
                    dir: -axis,
                    angle: det::atan2(5.0, 12.0),
                    side: 1.0,
                    ..BlendQuadric::default()
                };
                // The tangent meridian circle has centre (-15, 6) and radius 20:
                // its feet are (5, 6) and (45/13, 178/13). Its centre circle's
                // unsigned radius is 15, but the retained torus sheet has major -15.
                let middle = axis * (6.0 * scale);
                let centre = middle - radial * (15.0 * scale);
                let inputs = ClassInputs {
                    uv: [Point2::new(0.0, 0.0); 2],
                    offsets: [-20.0 * scale; 2],
                    centre,
                    tol: 1e-7,
                    ball_on_collapsed: true,
                    radii_can_change: false,
                };
                for faces in [[side, tip], [tip, side]] {
                    let blend = classify_faces(faces, &inputs);
                    let Some(ClassSurface::Implicit(torus)) =
                        class_surface(&blend, None, &LeaderMap::default())
                    else {
                        panic!("the coaxial supports define an implicit surface");
                    };
                    let Implicit::Torus {
                        centre: got,
                        major,
                        minor,
                        ..
                    } = torus
                    else {
                        panic!("the coaxial supports define a torus");
                    };
                    assert!(got.distance(middle) < 1e-10);
                    assert!((major + 15.0 * scale).abs() < 1e-10);
                    assert!((minor - 20.0 * scale).abs() < 1e-10);
                    assert!(
                        circle_spine_station(&blend, centre)
                            .unwrap()
                            .distance(centre)
                            < 1e-10
                    );
                    let first = axis * (6.0 * scale) + radial * (5.0 * scale);
                    let second = axis * (178.0 / 13.0 * scale) + radial * (45.0 / 13.0 * scale);
                    assert!(torus.distance(first) < 1e-10);
                    assert!(torus.distance(second) < 1e-10);
                }
            }
        }
    }

    #[test]
    fn a_coaxial_torus_and_plane_have_circular_spines_and_exact_feet() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let support = torus(30.0, 8.0, 1.0);
        let radius = 0.8;
        let offset = support.offset(-radius, 1e-7);
        let flat = plane(Point3::new(0.0, 0.0, radius), z);
        let radial = (offset.tube * offset.tube - radius * radius).sqrt();
        for sign in [-1.0, 1.0] {
            let centre = Point3::new(30.0 + sign * radial, 0.0, radius);
            for (a, b) in [(offset, flat), (flat, offset)] {
                let blend = classify(a, b, radius, centre);
                assert_eq!(blend.spine, BlendSpine::Circle);
                let station = circle_spine_station(&blend, centre).unwrap();
                assert!(station.distance(centre) < 1e-12, "{station:?}");
                let foot = support.foot(station).unwrap();
                let expected = Point3::new(
                    30.0 + sign * 8.0 * radial / offset.tube,
                    0.0,
                    8.0 * radius / offset.tube,
                );
                assert!(foot.distance(expected) < 1e-12, "{foot:?}");
                assert!((foot.distance(station) - radius).abs() < 1e-12);
            }
        }
        // A plane through the axis does not give a circular spine.
        let tilted = plane(Point3::ZERO, Vec3::new(1.0, 0.0, 0.0));
        let blend = classify(offset, tilted, radius, Point3::new(radius, 30.0, 0.0));
        assert_eq!(blend.spine, BlendSpine::Traced);
        for kind in [QuadricKind::Point, QuadricKind::Line, QuadricKind::Circle] {
            let collapsed = BlendQuadric {
                kind,
                dir: z,
                ..BlendQuadric::default()
            };
            for (a, b) in [(offset, collapsed), (collapsed, offset)] {
                assert_eq!(
                    classify(a, b, radius, Point3::ZERO).spine,
                    BlendSpine::Traced
                );
            }
        }
        assert_eq!(
            classify(offset, offset, radius, Point3::new(37.2, 0.0, 0.0)).spine,
            BlendSpine::Traced
        );
        let separate = cylinder(Point3::ZERO, z, 100.0, 1.0);
        assert_eq!(
            classify(offset, separate, radius, Point3::new(37.2, 0.0, 0.0)).spine,
            BlendSpine::Traced
        );
        assert!(support.foot(Point3::ZERO).is_none());
        assert!(support.foot(Point3::new(30.0, 0.0, 0.0)).is_none());
    }

    #[test]
    fn two_lines_meeting_are_a_point_and_coaxial_cylinders_no_spine() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let a = BlendQuadric {
            kind: QuadricKind::Line,
            dir: z,
            ..BlendQuadric::default()
        };
        let b = BlendQuadric {
            kind: QuadricKind::Line,
            dir: x,
            ..BlendQuadric::default()
        };
        let e = classify(a, b, 2.0, Point3::ZERO);
        assert_eq!(e.spine, BlendSpine::Point);
        assert_eq!(e.point, Point3::ZERO);
        let e = classify(
            cylinder(Point3::ZERO, z, 1.0, 1.0),
            cylinder(Point3::ZERO, z, 2.0, 1.0),
            1.0,
            Point3::new(1.0, 0.0, 0.0),
        );
        assert_eq!(e.spine, BlendSpine::Traced);
    }

    #[test]
    fn offsets_collapse_cylinders_and_spheres() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let c = cylinder(Point3::ZERO, z, 2.0, -1.0).offset(2.0, 1e-9);
        assert_eq!(c.kind, QuadricKind::Line);
        let c = cylinder(Point3::ZERO, z, 2.0, -1.0).offset(3.0, 1e-9);
        assert_eq!(
            (c.kind, c.radius, c.side),
            (QuadricKind::Cylinder, 1.0, 1.0)
        );
        let cone = BlendQuadric {
            kind: QuadricKind::Cone,
            dir: z,
            angle: std::f64::consts::FRAC_PI_4,
            ..BlendQuadric::default()
        };
        let p = Point3::new(1.0, 0.0, 1.0);
        assert!(cone.distance(p) < 1e-15);
        let n = cone.normal(p);
        let s = std::f64::consts::FRAC_1_SQRT_2;
        assert!((n - Vec3::new(s, 0.0, -s)).length() < 1e-15);
        // the offset passes through p + n
        assert!(cone.offset(1.0, 1e-9).distance(p + n) < 1e-14);
        let (a, bb, c) = cone.implicit();
        let x = [p.x, p.y, p.z];
        let mut v = c;
        for i in 0..3 {
            v += 2.0 * bb[i] * x[i];
            for j in 0..3 {
                v += x[i] * a[i][j] * x[j];
            }
        }
        assert!(v.abs() < 1e-14);
    }

    /// #16768: a torus's offset by its tube radius collapses onto its tube's circle only with
    /// the ball inside the tube; a cylinder far wider than the ball (a knife edge's R21 wall
    /// against a 2 mm ball) does not collapse.
    #[test]
    fn a_torus_collapses_by_its_tube_and_a_wide_cylinder_not() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let torus = BlendQuadric {
            kind: QuadricKind::Torus,
            dir: z,
            radius: 10.0,
            tube: 1.0,
            side: -1.0,
            ..BlendQuadric::default()
        };
        assert_eq!(torus.offset(1.0, 1e-9).kind, QuadricKind::Circle);
        assert_eq!(torus.offset(-1.0, 1e-9).kind, QuadricKind::Torus);
        assert_eq!(torus.offset(0.99, 1e-9).kind, QuadricKind::Torus);
        let wall = cylinder(Point3::ZERO, z, 21.0, -1.0);
        assert_eq!(wall.offset(2.0, 1e-9).kind, QuadricKind::Cylinder);
        assert_eq!(wall.offset(-2.0, 1e-9).kind, QuadricKind::Cylinder);
    }

    /// A ball wider than the cylinder, sphere or torus tube it is inside of is told from the
    /// face's own radius: a round of radius 2 under a ball of 8 or of 3, not under one of 2
    /// (as wide: its offset collapses, the other refusal) or of 1.5, and not from its outer
    /// side; a plane and a cone are never narrower than a ball.
    #[test]
    fn a_ball_wider_than_the_face_it_is_inside_of_is_told_by_the_faces_radius() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let tol = 1e-9;
        // side -1: the normal points to the axis, so a positive offset is inside
        let round = cylinder(Point3::ZERO, z, 2.0, -1.0);
        assert_eq!(round.narrower_than_a_ball(8.0, tol), Some(2.0));
        assert_eq!(round.narrower_than_a_ball(3.0, tol), Some(2.0));
        assert_eq!(round.narrower_than_a_ball(2.0, tol), None);
        assert_eq!(round.offset(2.0, tol).kind, QuadricKind::Line);
        assert_eq!(round.narrower_than_a_ball(1.5, tol), None);
        assert_eq!(round.narrower_than_a_ball(-8.0, tol), None);
        // side +1: the normal points away from the axis, so inside is a negative offset
        let pin = cylinder(Point3::ZERO, z, 2.0, 1.0);
        assert_eq!(pin.narrower_than_a_ball(-8.0, tol), Some(2.0));
        assert_eq!(pin.narrower_than_a_ball(8.0, tol), None);
        let ball = BlendQuadric {
            kind: QuadricKind::Sphere,
            radius: 5.0,
            side: -1.0,
            ..BlendQuadric::default()
        };
        assert_eq!(ball.narrower_than_a_ball(5.5, tol), Some(5.0));
        assert_eq!(ball.narrower_than_a_ball(4.5, tol), None);
        let tube = BlendQuadric {
            kind: QuadricKind::Torus,
            dir: z,
            radius: 10.0,
            tube: 1.0,
            side: -1.0,
            ..BlendQuadric::default()
        };
        assert_eq!(tube.narrower_than_a_ball(3.0, tol), Some(1.0));
        assert_eq!(tube.narrower_than_a_ball(0.5, tol), None);
        assert_eq!(tube.narrower_than_a_ball(-3.0, tol), None);
        assert_eq!(plane(Point3::ZERO, z).narrower_than_a_ball(8.0, tol), None);
        let cone = BlendQuadric {
            kind: QuadricKind::Cone,
            dir: z,
            angle: std::f64::consts::FRAC_PI_4,
            ..BlendQuadric::default()
        };
        assert_eq!(cone.narrower_than_a_ball(8.0, tol), None);
    }

    /// #16768: only a round whose definition is one ball's (its circle as section, no law,
    /// no chamfer, equal offsets) of the ball's radius is read as collapsing under it.
    #[test]
    fn only_a_round_of_the_balls_radius_collapses_under_it() {
        let tol = 1e-6;
        assert!(round_of_one_radius(1, false, false, [1.0, 1.0], 1.0, tol));
        assert!(round_of_one_radius(1, false, false, [1.0, -1.0], -1.0, tol));
        assert!(!round_of_one_radius(1, false, false, [1.0, 1.0], 0.99, tol));
        assert!(!round_of_one_radius(2, false, false, [1.0, 1.0], 1.0, tol));
        assert!(!round_of_one_radius(1, true, false, [1.0, 1.0], 1.0, tol));
        assert!(!round_of_one_radius(0, false, true, [1.0, 1.0], 1.0, tol));
        assert!(!round_of_one_radius(1, false, false, [1.0, 2.0], 1.0, tol));
    }

    fn collapsed(a: BlendQuadric, b: BlendQuadric, r: f64, centre: Point3) -> ExactBlend {
        let mut e = classify(a, b, r, centre);
        assert_eq!(e.spine, BlendSpine::Traced, "no class of the fork's");
        classify_ball_on_collapsed_offset(centre, 1e-7, &mut e);
        e
    }

    fn torus(major: f64, tube: f64, side: f64) -> BlendQuadric {
        BlendQuadric {
            kind: QuadricKind::Torus,
            dir: Vec3::new(0.0, 0.0, 1.0),
            radius: major,
            tube,
            side,
            ..BlendQuadric::default()
        }
    }

    #[test]
    fn a_torus_moved_in_by_its_tube_is_its_circle() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let t = torus(5.0, 2.0, -1.0);
        let p = Point3::new(5.0, 0.0, 2.0);
        // its normal towards its circle (side -1), along which it moves in
        assert!(t.distance(p) < 1e-15);
        assert!((t.normal(p) + z).length() < 1e-15);
        let c = t.offset(2.0, 1e-9);
        assert_eq!((c.kind, c.radius, c.tube), (QuadricKind::Circle, 5.0, 0.0));
        assert!(c.distance(Point3::new(0.0, -5.0, 0.0)) < 1e-15);
        assert!((c.distance(Point3::ZERO) - 5.0).abs() < 1e-15);
        // moved on past its circle: the tube the other way round
        let o = t.offset(3.0, 1e-9);
        assert_eq!((o.kind, o.tube, o.side), (QuadricKind::Torus, 1.0, 1.0));
        // no implicit form, no class of the fork's
        assert_eq!(t.implicit(), ([[0.0; 3]; 3], [0.0; 3], 0.0));
        // a plane square to the torus's axis: by symmetry about the axis the rolling ball's
        // centre runs on a circle about it, so the spine is that circle (exact), not traced
        let e = classify(t, plane(Point3::ZERO, z), 1.0, p);
        assert_eq!(e.spine, BlendSpine::Circle);
    }

    fn circle(point: Point3, axis: Vec3, radius: f64) -> BlendQuadric {
        BlendQuadric {
            kind: QuadricKind::Circle,
            point,
            dir: axis,
            radius,
            ..BlendQuadric::default()
        }
    }

    fn classify_pair(faces: [BlendQuadric; 2], offsets: [f64; 2], centre: Point3) -> ExactBlend {
        let inputs = ClassInputs {
            uv: [Point2::new(0.0, 0.0); 2],
            offsets,
            centre,
            tol: 1e-7,
            ball_on_collapsed: false,
            radii_can_change: false,
        };
        classify_faces(faces, &inputs)
    }

    #[test]
    fn a_circle_and_a_line_offset_to_a_torus_and_a_cylinder() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let ring = circle(Point3::new(0.0, 0.0, 10.0), z, 7.0);
        let up = ring.offset(10.0, 1e-6);
        assert_eq!(
            (up.kind, up.radius, up.tube, up.side),
            (QuadricKind::Torus, 7.0, 10.0, 1.0)
        );
        let down = ring.offset(-10.0, 1e-6);
        assert_eq!(
            (down.kind, down.radius, down.tube, down.side),
            (QuadricKind::Torus, 7.0, 10.0, -1.0)
        );
        let axis = BlendQuadric {
            kind: QuadricKind::Line,
            point: Point3::new(1.5, 0.0, 0.0),
            dir: z,
            ..BlendQuadric::default()
        };
        let tube = axis.offset(10.0, 1e-6);
        assert_eq!(
            (tube.kind, tube.radius, tube.side),
            (QuadricKind::Cylinder, 10.0, 1.0)
        );
        assert_eq!(ring.offset(1e-9, 1e-6).kind, QuadricKind::Circle);
        let foot = ring.foot(Point3::new(15.5, 0.0, 15.2678)).unwrap();
        assert!(
            foot.distance(Point3::new(7.0, 0.0, 10.0)) < 1e-12,
            "{foot:?}"
        );
        assert!(ring.foot(Point3::new(0.0, 0.0, 30.0)).is_none());
    }

    #[test]
    fn a_round_on_a_step_s_outer_circle_is_the_circle_spine() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let step = cylinder(Point3::ZERO, z, 5.5, 1.0);
        let ring = circle(Point3::new(0.0, 0.0, 10.0), z, 7.0);
        let centre = Point3::new(15.5, 0.0, 10.0 + 27.75f64.sqrt());
        let e = classify_pair([step, ring], [10.0, 10.0], centre);
        assert_eq!(e.spine, BlendSpine::Circle);
        assert!(
            e.dir.distance(z) < 1e-12 || e.dir.distance(-z) < 1e-12,
            "{:?}",
            e.dir
        );
        assert!(
            Vec3::new(e.point.x, e.point.y, 0.0).length() < 1e-12,
            "{:?}",
            e.point
        );
    }

    #[test]
    fn a_wall_and_an_edge_line_offset_to_a_line_spine() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let wall = plane(Point3::ZERO, x);
        let edge = BlendQuadric {
            kind: QuadricKind::Line,
            point: Point3::new(1.5, 0.0, 0.0),
            dir: z,
            ..BlendQuadric::default()
        };
        let centre = Point3::new(3.0, 6.75f64.sqrt(), 0.0);
        let e = classify_pair([wall, edge], [3.0, 3.0], centre);
        assert_eq!(e.spine, BlendSpine::Line);
        assert!(
            e.dir.distance(z) < 1e-12 || e.dir.distance(-z) < 1e-12,
            "{:?}",
            e.dir
        );
    }

    #[test]
    fn a_collapsed_offset_crossed_by_the_other_is_the_ball() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let line = cylinder(Point3::ZERO, x, 2.0, -1.0).offset(2.0, 1e-9);
        assert_eq!(line.kind, QuadricKind::Line);
        // a plane across the line: the one ball about the crossing, either way round
        let at = Point3::new(3.0, 0.0, 0.0);
        let n = Vec3::new(1.0, 1.0, 0.0).unitize().unwrap();
        let e = collapsed(line, plane(at, n), 2.0, at + y * 1e-9);
        assert_eq!(e.spine, BlendSpine::Point);
        assert!(e.point.distance(at) < 1e-15, "{:?}", e.point);
        let e = collapsed(plane(at, n), line, 2.0, at);
        assert_eq!(e.spine, BlendSpine::Point);
        // a plane the line runs in, or one it runs alongside: traced
        let e = collapsed(line, plane(Point3::ZERO, z), 2.0, at);
        assert_eq!(e.spine, BlendSpine::Traced);
        let e = collapsed(line, plane(z, z), 2.0, at);
        assert_eq!(e.spine, BlendSpine::Traced);
        // a crossing away from the centre is not this ball
        let e = collapsed(line, plane(at, n), 2.0, Point3::new(4.0, 0.0, 0.0));
        assert_eq!(e.spine, BlendSpine::Traced);

        // a torus's circle crossed by a plane through its axis
        let circle = torus(5.0, 2.0, -1.0).offset(2.0, 1e-9);
        let at = Point3::new(5.0, 0.0, 0.0);
        let e = collapsed(circle, plane(Point3::ZERO, y), 2.0, at + y * 1e-9);
        assert_eq!(e.spine, BlendSpine::Point);
        assert!(e.point.distance(at) < 1e-14, "{:?}", e.point);
        // the circle's own plane, and a plane touching it: traced
        let e = collapsed(circle, plane(Point3::ZERO, z), 2.0, at);
        assert_eq!(e.spine, BlendSpine::Traced);
        let e = collapsed(circle, plane(at, x), 2.0, at);
        assert_eq!(e.spine, BlendSpine::Traced);
        // (solidcore #3650) two collapsed offsets crossing: the one ball about the crossing,
        // either way round, the line in the circle's plane or a second circle across it
        let e = collapsed(circle, line, 2.0, at);
        assert_eq!(e.spine, BlendSpine::Point);
        assert!(e.point.distance(at) < 1e-15, "{:?}", e.point);
        let e = collapsed(line, circle, 2.0, at + y * 1e-9);
        assert_eq!(e.spine, BlendSpine::Point);
        assert!(e.point.distance(at) < 1e-15, "{:?}", e.point);
        let upright = BlendQuadric {
            kind: QuadricKind::Circle,
            point: Point3::new(5.0, 0.0, 3.0),
            dir: y,
            radius: 3.0,
            ..BlendQuadric::default()
        };
        let e = collapsed(circle, upright, 2.0, at);
        assert_eq!(e.spine, BlendSpine::Point);
        assert!(e.point.distance(at) < 1e-14, "{:?}", e.point);
        // a line touching the circle, one crossing it away from the centre, the circle
        // itself: traced
        let touching = BlendQuadric {
            dir: y,
            point: at,
            ..line
        };
        let e = collapsed(circle, touching, 2.0, at);
        assert_eq!(e.spine, BlendSpine::Traced);
        let off = BlendQuadric { point: y, ..line };
        let e = collapsed(circle, off, 2.0, at);
        assert_eq!(e.spine, BlendSpine::Traced);
        let e = collapsed(circle, circle, 2.0, at);
        assert_eq!(e.spine, BlendSpine::Traced);
    }

    #[test]
    fn fixed_centre_handles_collapsed_torus_circle() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let tol = 1e-7;
        // #17379 geometry: torus about (-16.08, 0, 0), axis +X, major radius sqrt(19^2 - 16.08^2),
        // tube radius 1.0, collapsed to its centre circle by an inward offset of 1.0.
        let r_major = (19.0f64 * 19.0 - 16.08 * 16.08).sqrt();
        let ring = BlendQuadric {
            kind: QuadricKind::Torus,
            point: Point3::new(-16.08, 0.0, 0.0),
            dir: x,
            radius: r_major,
            tube: 1.0,
            side: -1.0,
            ..BlendQuadric::default()
        }
        .offset(1.0, 1e-9);
        assert_eq!(ring.kind, QuadricKind::Circle);
        // Offset plane z = 9 crosses the circle at (-16.08, ±sqrt(19^2 - 16.08^2 - 9^2), 9).
        let z9 = plane(Point3::new(0.0, 0.0, 9.0), z);
        let y_c = (19.0f64 * 19.0 - 16.08 * 16.08 - 9.0 * 9.0).sqrt();
        let c_neg = fixed_centre(&ring, &z9, Point3::new(-17.07, -2.94, 10.0), tol).unwrap();
        let c_pos = fixed_centre(&ring, &z9, Point3::new(-17.09, 2.79, 10.0), tol).unwrap();
        assert!(
            c_neg.distance(Point3::new(-16.08, -y_c, 9.0)) < 1e-13,
            "{c_neg:?}"
        );
        assert!(
            c_pos.distance(Point3::new(-16.08, y_c, 9.0)) < 1e-13,
            "{c_pos:?}"
        );
        // Parallel, tangent, and non-intersecting planes have no transversal single crossing.
        assert!(
            fixed_centre(&ring, &plane(Point3::new(-16.08, 0.0, 0.0), x), c_pos, tol).is_none()
        );
        assert!(
            fixed_centre(&ring, &plane(Point3::new(0.0, 0.0, r_major), z), c_pos, tol).is_none()
        );
        assert!(fixed_centre(
            &ring,
            &plane(Point3::new(0.0, 0.0, r_major + 1.0), z),
            c_pos,
            tol
        )
        .is_none());
        // Transversal crossing with a cylinder (delegated to curve_crosses_quadric).
        let cyl = cylinder(Point3::new(-16.08, 0.0, 0.0), y, 9.0, 1.0);
        let c_cyl = fixed_centre(&ring, &cyl, Point3::new(-16.08, 4.5, 9.0), tol).unwrap();
        assert!(
            c_cyl.distance(Point3::new(-16.08, y_c, 9.0)) < 1e-11,
            "{c_cyl:?}"
        );
    }

    #[test]
    fn curves_cross_in_closed_form() {
        let tol = 1e-7;
        let (x, y, z) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let line = |point: Point3, dir: Vec3| BlendQuadric {
            kind: QuadricKind::Line,
            point,
            dir,
            ..BlendQuadric::default()
        };
        let circle = |point: Point3, dir: Vec3, radius: f64| BlendQuadric {
            kind: QuadricKind::Circle,
            point,
            dir,
            radius,
            ..BlendQuadric::default()
        };
        let close = |p: Option<Point3>, q: Point3, within: f64| {
            let p = p.unwrap_or_else(|| panic!("no crossing, expected {q:?}"));
            assert!(p.distance(q) <= within, "{p:?} vs {q:?}");
        };

        // a line in the circle's plane: both ends of its chord, the one nearest `near`, either
        // way round; and far from the origin, the same points moved
        let ring = circle(Point3::new(0.0, 0.0, 2.0), z, 12.0);
        let axis = line(Point3::new(-5.0, 0.0, 2.0), y);
        let r119 = 119.0f64.sqrt();
        let hi = Point3::new(-5.0, r119, 2.0);
        let lo = Point3::new(-5.0, -r119, 2.0);
        close(
            curves_cross(&axis, &ring, Point3::new(-4.0, 11.0, 3.0), tol),
            hi,
            1e-14,
        );
        close(
            curves_cross(&ring, &axis, Point3::new(-4.0, -11.0, 3.0), tol),
            lo,
            1e-14,
        );
        let far = Vec3::new(1e6, -1e6, 1e6);
        let moved = |mut q: BlendQuadric| {
            q.point += far;
            q
        };
        close(
            curves_cross(&moved(axis), &moved(ring), hi + far, tol),
            hi + far,
            1e-8,
        );
        // a line across the circle's plane, through the circle and beside it
        let upright = line(Point3::new(12.0, 0.0, -7.0), z);
        close(
            curves_cross(&upright, &ring, Point3::ZERO, tol),
            Point3::new(12.0, 0.0, 2.0),
            1e-14,
        );
        assert!(curves_cross(
            &line(Point3::new(12.5, 0.0, 0.0), z),
            &ring,
            Point3::ZERO,
            tol
        )
        .is_none());

        // a line just inside the circle crosses it twice about 2 sqrt(24e-7) apart; one
        // touching it (its chord within tol) or missing it does not
        let xin = 12.0 - 1e-7;
        let inside = line(Point3::new(xin, 0.0, 2.0), y);
        let half = ((12.0 - xin) * (12.0 + xin)).sqrt();
        close(
            curves_cross(&inside, &ring, Point3::new(12.0, 1.0, 2.0), tol),
            Point3::new(xin, half, 2.0),
            1e-15,
        );
        for at in [12.0, 12.0 - 1e-16, 12.0 + 1e-9] {
            let touching = line(Point3::new(at, 0.0, 2.0), y);
            assert!(curves_cross(&touching, &ring, Point3::new(12.0, 0.0, 2.0), tol).is_none());
        }

        // two circles in planes square to each other, crossing once at (0, 1, 0) (the start
        // a Newton step from (1, 0, 0) on the plane x = 0 would stand still at)
        let unit = circle(Point3::ZERO, z, 1.0);
        let across_it = circle(Point3::new(0.0, 0.5, 0.0), x, 0.5);
        close(
            curves_cross(&unit, &across_it, x, tol),
            Point3::new(0.0, 1.0, 0.0),
            1e-15,
        );
        // two circles in one plane: the ends of their common chord; touching, the same
        // circle, or a circle of no radius: none
        let beside = circle(x, z, 1.0);
        let h = 0.75f64.sqrt();
        close(
            curves_cross(&unit, &beside, Point3::new(0.5, 1.0, 0.0), tol),
            Point3::new(0.5, h, 0.0),
            1e-15,
        );
        // two circles of radius 100 in planes 1e-8 apart in angle, both through (100, 0, 0):
        // the crossing, either way round
        let flat = circle(Point3::ZERO, z, 100.0);
        let tilted = circle(
            Point3::new(40.0, -80.0, 6e-7),
            Vec3::new(1e-8, 0.0, 1.0),
            100.0,
        );
        let at = Point3::new(100.0, 0.0, 0.0);
        close(curves_cross(&flat, &tilted, at, tol), at, 1e-12);
        close(curves_cross(&tilted, &flat, at, tol), at, 1e-12);
        assert!(curves_cross(&unit, &circle(x * 2.0, z, 1.0), x, tol).is_none());
        assert!(curves_cross(&unit, &unit, x, tol).is_none());
        assert!(curves_cross(&axis, &circle(hi, z, 0.0), hi, tol).is_none());
        // a NaN in either curve: none
        assert!(curves_cross(&axis, &circle(hi, z, f64::NAN), hi, tol).is_none());
        assert!(curves_cross(&line(Point3::new(f64::NAN, 0.0, 2.0), y), &ring, hi, tol).is_none());
    }

    #[test]
    fn fixed_centre_handles_two_intersecting_collapsed_lines() {
        let tol = 1e-7;
        let theta = 22.5_f64.to_radians();
        let (ct, st) = (det::cos(theta), det::sin(theta));
        let apex = Point3::new(2.0 / st, 0.0, 8.0);
        let d0 = Vec3::new(ct, -st, 0.0);
        let d1 = Vec3::new(ct, st, 0.0);
        let l0 = cylinder(apex + d0 * 5.0, d0, 2.0, -1.0).offset(2.0, 1e-9);
        let l1 = cylinder(apex + d1 * 7.0, d1, 2.0, -1.0).offset(2.0, 1e-9);
        assert_eq!(l0.kind, QuadricKind::Line);
        assert_eq!(l1.kind, QuadricKind::Line);

        // Two non-parallel intersecting cylinder axes meet at the fixed sphere centre.
        let c = fixed_centre(&l0, &l1, Point3::new(0.0, 0.0, 8.0), tol).unwrap();
        assert!(c.distance(apex) < 1e-12, "{c:?} vs {apex:?}");

        // Parallel and skew lines have no single transversal intersection.
        let parallel = cylinder(apex + Vec3::new(0.0, 1.0, 0.0), d0, 2.0, -1.0).offset(2.0, 1e-9);
        assert!(fixed_centre(&l0, &parallel, apex, tol).is_none());
        let skew = cylinder(apex + Vec3::new(0.0, 0.0, 1.0), d1, 2.0, -1.0).offset(2.0, 1e-9);
        assert!(fixed_centre(&l0, &skew, apex, tol).is_none());

        // (solidcore #3650) a line and a torus's centre circle in one plane: the rib foot's
        // axis x = -5 crossing the boss foot's circle rho = 12, both at z = 2, at
        // (-5, sqrt(119), 2), either way round; a line touching the circle there has none
        let foot = cylinder(
            Point3::new(-5.0, 0.0, 2.0),
            Vec3::new(0.0, 1.0, 0.0),
            2.0,
            -1.0,
        )
        .offset(2.0, 1e-9);
        let ring = BlendQuadric {
            kind: QuadricKind::Torus,
            point: Point3::new(0.0, 0.0, 2.0),
            dir: Vec3::new(0.0, 0.0, 1.0),
            radius: 12.0,
            tube: 2.0,
            side: -1.0,
            ..BlendQuadric::default()
        }
        .offset(2.0, 1e-9);
        assert_eq!(
            (foot.kind, ring.kind),
            (QuadricKind::Line, QuadricKind::Circle)
        );
        let ball = Point3::new(-5.0, 119.0f64.sqrt(), 2.0);
        let near = Point3::new(-4.0, 11.0, 2.5);
        for c in [
            fixed_centre(&foot, &ring, near, tol).unwrap(),
            fixed_centre(&ring, &foot, near, tol).unwrap(),
        ] {
            assert!(c.distance(ball) < 1e-13, "{c:?} vs {ball:?}");
        }
        let touching = BlendQuadric {
            point: Point3::new(-12.0, 0.0, 2.0),
            ..foot
        };
        assert!(fixed_centre(&touching, &ring, near, tol).is_none());
    }

    /// T-7758: a biquadratic patch whose boundary `u = 0` collapses to one point, as a chamfer
    /// between two cylinders pinches out where they meet tangentially, its net there off that
    /// point by rounding noise (1e-15). On that boundary `Sv` is that noise, `|Su x Sv|` is
    /// about `|Su| |Sv|`, and the second derivatives against so small a first fundamental form
    /// read curvatures of about 1e14: a face 1e-14 wide, which named a 1 mm round refused as
    /// limited to 0 mm. The boundary is a pole: no bending is read there. Inside the patch
    /// the bending reads as before, of the patch's own size (its net spans 10 with a bulge of
    /// 2 to 4, so its curvatures are well under 1).
    #[test]
    fn a_collapsed_boundary_reads_no_bending() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
        use crate::nurbs::math::{CPoint, NOW};
        let k = Kernel::default();
        let noise = 1e-15;
        let row = |i: usize| -> Vec<CPoint> {
            (0..3_i32)
                .map(|j| {
                    let jf = f64::from(j);
                    match i {
                        0 => CPoint::new(0.0, noise * jf, noise * jf * jf, NOW),
                        1 => CPoint::new(5.0, -5.0 + 5.0 * jf, if j == 1 { 3.0 } else { 1.0 }, NOW),
                        _ => CPoint::new(
                            10.0,
                            -10.0 + 10.0 * jf,
                            if j == 1 { 4.0 } else { 0.0 },
                            NOW,
                        ),
                    }
                })
                .collect()
        };
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let s = Surface::from(BSplineSurface::from_nurb(
            crate::nurbs::srf_basic::Surface::new(
                vec![row(0), row(1), row(2)],
                2,
                2,
                knots.clone(),
                knots,
            )
            .unwrap(),
            false,
        ));
        let at = Point2::new(0.0, 0.5);
        // the old pole test alone (against |Su| |Sv|) does not see the pole here
        let flags = EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half: true,
            non_zero_tangents: false,
        };
        let d = s.evaluate(&k, at, 1, 1, flags).unwrap();
        let (su, sv) = (d[1][0], d[0][1]);
        assert!(sv.length() < 1e-13 && su.length() > 1.0, "{su:?} {sv:?}");
        assert!(su.cross(sv).length() > EFF_ZERO * su.length() * sv.length());
        for off in [1.0, -1.0] {
            assert!(
                bending_toward_ball(&k, &s, at, off).unwrap().is_none(),
                "{off}"
            );
            let inside = bending_toward_ball(&k, &s, Point2::new(0.5, 0.5), off)
                .unwrap()
                .expect("the bending reads inside the patch");
            assert!(
                inside.k_max.abs() < 1.0 && inside.k_min.abs() < 1.0,
                "{} {}",
                inside.k_max,
                inside.k_min
            );
        }
    }
}
