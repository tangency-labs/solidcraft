//! The foot blend (#15129, jyviko's definition for weld beads): a blend set by its legs, not
//! by a rolling ball. Its leader is the joint edge `e(t)` itself, the root line. At each `t`
//! the foot on support `S_i` is the point of `S_i` in the plane square to `e'(t)` through
//! `e(t)`, at the leg's distance `z_i` from `e(t)` on that face's side: two equations per foot,
//! `(F - e(t)) . e'(t) = 0` and `|F - e(t)| = z_i`, in the foot's two surface parameters. The
//! section (the chord, or the bead's arc with its sagitta, or two arcs meeting on the chord's
//! middle, each over its half-chord at its own sagitta: [`BeadFace`]) lies between the two feet
//! in that same plane; each half is bounded on its own and a refusal names the half
//! ([`FitMeasure::SagittaFirstHalf`], [`FitMeasure::SagittaSecondHalf`]). A leg so measured is what a leg gauge measures: straight from the root to the
//! toe, at every station, on any supports.
//!
//! On a curved support the circle of radius `z_i` in the station's plane can meet the surface's
//! section there twice; the foot is the one on the branch that leaves `e(t)` along the face.
//! That direction is `b_i = sigma_i unit(n_i x e'(t))`, `n_i` the support's own normal at the
//! root and `sigma_i = +-1` the face's **side**, read once from the part where the blend is
//! made ([`FootBlend::of_edge`]) and kept in the definition, so a foot blend rebuilds from its
//! definition alone, without the part ([`FootBlendDefinition`]). Newton starts from
//! `e(t) + z_i b_i` dropped onto the support; where it ends on the other branch, finds no
//! foot or does not converge, it starts again from the previous station's foot before the
//! station is refused. Between the stations the foot is proved on that branch: a chain of
//! Krawczyk boxes over the leg, from the root to the toe (`FootBlend::prove_chain`). The
//! stations of a section face's net are not searched: each of their feet is solved from the
//! proved piece that covers it and checked to lie in that piece's box
//! (`FootBlend::piece_foot`), so a foot that is not found there is a defect, not a leg too
//! large.
//!
//! A span's end is square (a planar cap in the station's plane), tapered or rounded
//! ([`BeadEnd`]). A shaped end is a **leg law** ([`FootRamp`]): over the end's zone the legs
//! and the sagitta shrink together by one share, down to the root itself at the tip; nothing
//! is cut. Each station's feet are solved on the supports at those legs: between two planes
//! that is the full section scaled about the root, on a curved support a section of its own.
//! A taper's share falls in a straight line over a zone as long as the bead is high (the
//! bead's middle comes down at 45 degrees); a rounded end's share is `sin(theta)` over a zone
//! one bead reach long, its stations placed by the angle `theta`, so on flat plates each toe's
//! outline is a quarter ellipse, the zone's length along the joint and that toe's leg across
//! it: a round where the leg is the reach.
//!
//! A station refused is a typed failure ([`crate::error::blend::BlendFailure`]): no toe at
//! the leg on the face's side, or an arc that would cut into a face, are refusals that name
//! a size that builds where one is proved (a leg at which that side's feet are proved over
//! the weld's segments, the sagitta's least bound enclosed over its spans) and no size
//! otherwise; a Newton that does not converge is [`BlendFailure::StationDidNotConverge`]; a
//! section face that does not hold its tolerance is [`BlendFailure::SkinPastStationCap`].
//!
//! The face's definition ([`FootBlendDefinition`], kept on its net) holds the supports, their
//! sides, the leader as its B-spline form and the face's piece of it, the legs, the sagitta,
//! the weld's spans and end shapes, the fit tolerance and the motions the net took. Its
//! rebuild is the same section face made again from it; its check compares the net with
//! that rebuild. The feet are proved over each segment the bead is built in
//! ([`FootBlend::prove_feet`]: each side on its own, on pieces the segment sets, one root per
//! box for every point of each piece, Krawczyk, joined to the root on the face's branch; then
//! the corner's rise), by the one proof the build, a size's search and the record's rebuild
//! all run; where the feet's series are enclosed the net is certified
//! within the fit tolerance ([`FootBlend::chord_net`], [`FootBlend::arc_net`]), elsewhere its
//! fit is **sampled** (at the midpoints between stations), not proved.
//!
//! Not upstream (solidcore's). No recursion.

pub mod bead_end;
pub mod foot_end;
pub use bead_end::{
    bead_pair, face_holds, face_holds_except, face_holds_over_holes, hole_loops, read_edge_use,
    BeadEnd,
};
use bead_end::{
    continuing_faces, held_on_any, reach_box, reaching_support, rims_fall_away, with_holes,
    FacesWithHoles,
};

/// A piece `cut_stretch` gives back: its two stations and the index that goes with them.
type CutPiece = (FootStation, FootStation, usize);

use crate::blend::fillet_executive::supported::is_radius_supported;
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::Curve;
use crate::error::blend::BlendFailure;
use crate::error::{Bound, Failure, Fit, FitMeasure, Result, Site, SolidError, TargetEdge};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::{Counted, Kernel};
use crate::math::det;
use crate::math::EFF_ZERO_RAD;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::surface::procedural_blend::bead::{
    half_bound, half_sagitta_bound, overhang_bound, planar_half_bound, sagitta_bound, BeadFace,
    BeadFaceExt, HALF_WEIGHT_ROUNDING, MIN_HALF_WEIGHT,
};
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::sweep::section_blend::Motion;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, LoopId};

const OP: &str = "blend::foot_blend";
const OP_RECERTIFY: &str = "blend::foot_blend::FootBlendDefinition::recertify";

/// A failure of the foot blend that is the kernel's fault: `why` names the step and why
/// (the docs' failure-codes §6).
fn defect(why: &'static str) -> SolidError {
    SolidError::blend(OP, BlendFailure::Defect { why })
}

/// The most Newton steps a foot takes.
const NEWTON_STEPS: usize = 40;

/// The most halvings the search for a leg that fits takes: they take a leg of 1e6 down to well
/// under the bracket's stop, `1e-7 (1 + hi)` with `hi` its upper end; past a leg of about
/// `1e-7 * 2^64` they end first.
const FIT_STEPS: usize = 64;

/// How narrow a leg fit's bracket is halved, as a share of `1 +` its upper end: the size named
/// is within this of the largest leg that holds. A ten-millionth is a hundredth of a body's
/// default tolerance (1e-5), so the size named reads the same at any tolerance a leg is
/// compared at, and [`FIT_STEPS`] halvings reach it from any leg below `1e-7 * 2^64`. Chosen
/// for that, not derived from the faces.
const LEG_FIT_BRACKET: f64 = 1e-7;

/// The most halvings the search for a leg whose feet are proved takes below the largest leg
/// that finds its toes ([`FootBlend::leg_fit`]): each is a proof of one side over the weld's
/// segments, and the leg named is a proved one, not the largest proved, so the search is kept
/// short. Chosen for that cost, not derived from the faces.
const PROVED_LEG_STEPS: usize = 16;

/// How narrow that search's bracket is halved, as a share of its upper end: a thousandth of
/// the leg. Chosen with [`PROVED_LEG_STEPS`]: ten halvings reach it.
const PROVED_LEG_BRACKET: f64 = 1e-3;

/// How many steps [`FootBlend::angle_range`] reads the angle at along the joint. Round a whole
/// saddle a step is under 6 degrees of the tube, where an extreme reads short by under a
/// thousandth of its swing (`1 - cos(3 degrees)`). Chosen for that, not derived from the faces.
pub const ANGLE_SAMPLES: u32 = 64;

/// One support of a foot blend: its surface, the face it is on the part (where the blend was
/// made from one), and the face's side.
#[derive(Debug, Clone)]
pub struct FootSide {
    /// The face of the part, where the blend was made from one ([`FootBlend::of_edge`]).
    pub face: Option<FaceId>,
    /// The support's surface.
    pub surface: Surface,
    /// The face's side, `+1` or `-1`: the face leaves the root along `side (n x e')`, `n`
    /// the surface's own normal there and `e'` the leader's tangent.
    pub side: f64,
}

/// A foot blend's leader and supports: the joint edge's curve, as its B-spline form, over
/// its interval, and the edge's two faces. They are read through [`FootBlend::edge`],
/// [`FootBlend::leader`], [`FootBlend::interval`] and [`FootBlend::sides`] and are not
/// changed once the blend is made, so what was read from the edge with them (the wedge of a
/// straight edge between two planes) stays the joint's.
#[derive(Debug, Clone)]
pub struct FootBlend {
    /// The joint edge of the part, where the blend was made from one.
    edge: Option<EdgeId>,
    /// The leader: the edge's curve as its B-spline form, in the edge curve's parameter.
    leader: BSplineCurve,
    /// The leader as a curve, for its evaluations.
    curve: Curve,
    /// The edge's interval on its curve.
    interval: Extent1d,
    /// The two supports, support 1 first.
    sides: [FootSide; 2],
    /// Whether the joint closes on itself (its start vertex is its end vertex).
    pub closed: bool,
    /// Whether the supports' faces are of two bodies ([`FootBlend::of_faces`]): a face id
    /// alone then does not say whose face it is, so refusals name no face.
    bodies: bool,
    /// The wedge between the faces of a straight edge between two planes, as the planar
    /// bead's frame reads it (from the edge uses' binormals at the middle of the edge):
    /// there the sagitta's bound is the planar bead's own
    /// ([`FootBlend::sagitta_bound`]). `None` for any other joint.
    planar: Option<f64>,
    /// Each support's face's box, where the blend was made from a part's faces: every point
    /// of the face lies in it, which bounds how far the face reaches from a root
    /// ([`FootBlend::reach_below`]). `None` where there is no face.
    boxes: [Option<crate::geom::extent3d::Extent3d>; 2],
    /// Whether the joint's start, and its end, is a corner where its bead meets another
    /// (`weld_bead`'s corners): a span that reaches it ends square there, whatever shape the
    /// weld asks for its ends ([`FootBlend::span_shapes`]).
    square_at: [bool; 2],
}

/// One station of a foot blend: the root and the two feet, with each foot's surface
/// parameters and the root's on each support.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootStation {
    /// The leader's parameter.
    pub t: f64,
    /// The root `e(t)`.
    pub root: Point3,
    /// The leader's unit tangent there, the station plane's normal.
    pub tangent: Vec3,
    /// The feet on support 1 and support 2: solved to rounding, except a foot taken at the
    /// edge of its support's domain (`rim_foot`), which is the support's point there, within
    /// twice `FOOT_ROOT_GAP` (a micrometre) of the foot its equations name: proved where the
    /// support's NURBS form is the support and the proof decides, otherwise to first order.
    pub feet: [Point3; 2],
    /// Each foot's parameters on its support.
    pub uv: [Point2; 2],
    /// The root's parameters on each support.
    pub root_uv: [Point2; 2],
}

/// Why a foot was not found.
#[derive(Debug, Clone, Copy, PartialEq)]
enum MissKind {
    /// No point of the face at the leg on its side: the foot's solve ended on the other
    /// side, where the equations are singular, or on the rim of the support's domain; or,
    /// where it did not converge, the face's section is proved not to reach the leg
    /// ([`FootBlend::decided`], #23874).
    NoToe,
    /// Newton did not converge, from either start.
    NotConverged {
        residual: f64,
        step: f64,
        tolerance: f64,
    },
    /// A point did not drop onto the support, or its normal is not defined there: a defect.
    Stage,
    /// A foot solved from the piece it is proved over (`FootBlend::piece_foot`) is not the
    /// proved one: no piece covers the station, Newton ended on the other side or where the
    /// equations are singular, or its foot lies off the piece's box by more than
    /// `tolerance`. A defect: the foot is proved to be in that box.
    NotProved { tolerance: f64 },
}

/// A station not made: where, on which side, and why; or an arc past its bound there.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Miss {
    /// Support `side`'s foot at `t`.
    Foot { t: f64, side: usize, kind: MissKind },
    /// The arc at `t` (or one half of the face, as `measure` names it) cuts into a face: its
    /// `|sagitta|` is past its bound there.
    Cuts {
        t: f64,
        root: Point3,
        measure: FitMeasure,
    },
}

/// One part of a bead's face whose sagitta is bounded on its own: the whole arc, or one half
/// of a face of two ([`BeadFace::Halves`]), over its own half-chord.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FacePart {
    /// Its sagitta: `> 0` convex, `< 0` concave.
    sagitta: f64,
    /// `None` for the arc; `Some(i)` for half `i` (0 or 1), the one from foot `i` to the
    /// chord's middle.
    half: Option<usize>,
}

impl FacePart {
    /// The whole arc at `sagitta`.
    const fn arc(sagitta: f64) -> Self {
        Self {
            sagitta,
            half: None,
        }
    }

    /// The parts of `face`, a concave one first: where a support does not prove a concave
    /// part's bound, that refusal comes first, as the concave gate's does.
    fn of(face: BeadFace) -> Vec<Self> {
        let mut parts = match face {
            BeadFace::Arc(sagitta) => vec![Self::arc(sagitta)],
            BeadFace::Halves([first, second]) => vec![
                Self {
                    sagitta: first,
                    half: Some(0),
                },
                Self {
                    sagitta: second,
                    half: Some(1),
                },
            ],
        };
        parts.sort_by_key(|p| p.sagitta >= 0.0);
        parts
    }

    /// The measure a refusal of this part's sagitta names.
    const fn measure(self) -> FitMeasure {
        match self.half {
            None => FitMeasure::Sagitta,
            Some(0) => FitMeasure::SagittaFirstHalf,
            Some(_) => FitMeasure::SagittaSecondHalf,
        }
    }
}

/// What one Newton run ended on.
enum Newton {
    Found(Point3, Point2),
    WrongSide,
    Singular,
    NotConverged {
        residual: f64,
        step: f64,
        uv: Point2,
    },
}

/// The B-spline form of an edge's curve, in the curve's own parameter: a B-spline as it is,
/// a line or a conic by its stored NURBS form.
fn leader_of(curve: &Curve) -> Result<BSplineCurve> {
    use crate::curve::curve::p2::CurveKind;
    match curve.kind() {
        CurveKind::BSpline(b) => Ok(b.clone()),
        CurveKind::Line(l) => Ok(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) => Ok(e.base().clone()),
        CurveKind::Parabola(p) => Ok(p.base().clone()),
        CurveKind::Hyperbola(h) => Ok(h.base.clone()),
        _ => Err(SolidError::invalid_input(
            OP,
            "a joint edge whose curve has no B-spline form",
        )),
    }
}

/// `form`, the NURBS form of `curve`, over `[a, b]`: a line's (degree 1, two points) by its points
/// there, any other as it is. A line read from a record is unbounded: its form's two points lie some
/// 1e8 mm off, where a coordinate is known to 1e-8 mm only.
///
/// # Errors
///
/// Those of the evaluation.
fn form_over(
    k: &Kernel,
    form: crate::blend::fillet_section::certificate::NurbsCurve,
    curve: &Curve,
    [a, b]: [f64; 2],
) -> Result<crate::blend::fillet_section::certificate::NurbsCurve> {
    let line = form.p == 1 && form.n == 2 && form.pw.get(3) == form.pw.get(7);
    if line && a < b {
        let (p, q) = (curve.evaluate_point(k, a)?, curve.evaluate_point(k, b)?);
        return Ok(crate::blend::fillet_section::certificate::NurbsCurve {
            p: 1,
            n: 2,
            u: vec![a, a, b, b],
            pw: vec![p.x, p.y, p.z, 1.0, q.x, q.y, q.z, 1.0],
        });
    }
    Ok(form)
}

/// The support's unnormalised normal `S_u x S_v` at `uv`, or `None` where its derivatives are
/// missing.
pub fn normal_at(k: &Kernel, surface: &Surface, uv: Point2) -> Result<Option<Vec3>> {
    let d = surface.evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
    Ok(
        match (
            d.get(1).and_then(|r| r.first()),
            d.first().and_then(|r| r.get(1)),
        ) {
            (Some(&du), Some(&dv)) => Some(du.cross(dv)),
            _ => None,
        },
    )
}

/// `point` dropped onto `surface` near `near`: its parameters, or `None` where the drop fails.
fn dropped(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    point: Point3,
    near: Option<Point2>,
) -> Result<Option<Point2>> {
    let d = surface.drop_point::<crate::surface::surface::p4::NoObject>(
        k,
        point,
        domain,
        &DropPointOptions {
            guess_uv: near,
            ..DropPointOptions::default()
        },
    )?;
    Ok(d.success.then_some(d.result_uv))
}

impl FootBlend {
    /// The joint edge of the part, where the blend was made from one.
    #[must_use]
    pub fn edge(&self) -> Option<EdgeId> {
        self.edge
    }

    /// The leader: the edge's curve as its B-spline form, in the edge curve's parameter.
    #[must_use]
    pub fn leader(&self) -> &BSplineCurve {
        &self.leader
    }

    /// The edge's interval on its curve.
    #[must_use]
    pub fn interval(&self) -> &Extent1d {
        &self.interval
    }

    /// Whether the joint is a straight edge between two planes, as the planar bead's frame
    /// reads it ([`FootBlend::of_edge`]): there the planar bead is built, exact
    /// (`solidcore_blend::blend::weld_bead::bead_body`).
    #[must_use]
    pub fn is_planar(&self) -> bool {
        self.planar.is_some()
    }

    /// The two supports, support 1 first.
    #[must_use]
    pub fn sides(&self) -> &[FootSide; 2] {
        &self.sides
    }

    /// The foot blend of `edge` of `target`: its curve as its B-spline form, and its two
    /// supports, the faces of `pair` in its order (support 1 first) or, where none is given,
    /// the edge's two faces, each read on its edge use toward the other face
    /// (`solidcore_blend::blend::weld_bead::bead_pair`: on a sheet as on a solid, the blend lies in the
    /// angle under 180 degrees between them), with its side read from that use's direction
    /// into the face at the middle of the edge. `target` is only read
    /// (`solidcore_blend::blend::weld_bead::read_edge_use`: no surface cache is built on it and no copy
    /// of it is made).
    ///
    /// # Errors
    ///
    /// Native invalid input for an edge with no curve or no B-spline form of it in its own
    /// parameter, a face with no surface, a face that does not leave the edge across it, an
    /// outside or tangent stretch at the stations read, and those of the pair; those of the
    /// evaluations.
    pub fn of_edge(
        k: &Kernel,
        target: &Brep,
        edge_id: EdgeId,
        pair: Option<[FaceId; 2]>,
    ) -> Result<Self> {
        crate::profile::profile_scope!(k, "weld::foot::of_edge");
        let curve = target
            .edge(edge_id)?
            .curve
            .clone()
            .ok_or_else(|| SolidError::invalid_input(OP, "an edge with no curve"))?;
        let leader = leader_of(&curve)?;
        let interval = edge::interval(target, edge_id)?;
        let mut blend = Self::from_parts(leader, interval, [None, None], [1.0, 1.0])?;
        blend.edge = Some(edge_id);
        // the leader's form runs as the edge's curve: the same points at the same parameters
        let tol = edge::tolerance(target, edge_id)?.max(1e-9);
        for t in [interval.min(), interval.evaluate(0.5), interval.max()] {
            let on = |c: &Curve| -> Result<Point3> {
                c.evaluate(k, t, 0, false, false)?
                    .first()
                    .copied()
                    .ok_or_else(|| defect("evaluating the joint edge's curve or its B-spline leader at a parameter of the edge's own interval returned no point"))
            };
            if on(&curve)?.distance(on(&blend.curve)?) > tol {
                return Err(SolidError::invalid_input(
                    OP,
                    "a joint edge whose curve's B-spline form runs in another parameter",
                ));
            }
        }
        let middle = interval.evaluate(0.5);
        let (_, tangent) = blend.root_at(k, middle)?;
        let picked = bead_pair(k, target, edge_id, pair, middle)?;
        let mut sides: Vec<FootSide> = Vec::with_capacity(2);
        for side in &picked {
            let surface = target
                .face(side.face)?
                .surface
                .clone()
                .ok_or_else(|| SolidError::invalid_input(OP, "a face with no surface"))?;
            let across = normal_at(k, &surface, side.uv)?
                .map(|n| n.cross(tangent))
                .ok_or_else(|| defect("the support's surface had no normal at the joint's middle, where the edge use was just read on it"))?;
            let dot = across.dot(side.into);
            // the direction into the face lies in it, square to the edge, as `n x e'` does: on
            // a face that lies on its surface the two are parallel and their cosine is 1 or -1,
            // whose sign is the face's side. A half (60 degrees) sits midway between a cosine
            // that tells the side and 0, where it tells nothing: chosen, not derived
            if dot.abs() <= 0.5 * across.length() * side.into.length() {
                return Err(SolidError::invalid_input(
                    OP,
                    "a face that does not leave the edge across it",
                ));
            }
            sides.push(FootSide {
                face: Some(side.face),
                surface,
                side: dot.signum(),
            });
        }
        // an inside corner all along: the second face rises on the first one's outer side,
        // `n1 . b2` the sine of its rise (both unit), read against the angle zero on the uses
        // the pair was read on (checked at the middle there); an outside or tangent stretch
        // would bury the bead in the part or close it through the edge. Read at 9 stations
        // here, the quick refusal; between them the rise is proved to keep its sign
        // (FootBlend::prove_rise)
        let [first, second] = picked;
        for i in 1..=9 {
            let t = interval.evaluate(f64::from(i) / 10.0);
            let (_, n1, _) = read_edge_use(k, target, first.eu, t)?;
            let (b2, _, _) = read_edge_use(k, target, second.eu, t)?;
            if n1.unitize()?.dot(b2) <= EFF_ZERO_RAD {
                return Err(SolidError::invalid_input(
                    OP,
                    "a weld bead lies in an inside corner (a concave edge) only, not on an outside or a tangent edge",
                ));
            }
        }
        let into_faces = [(first.normal, first.into), (second.normal, second.into)];
        let [a, b] = <[FootSide; 2]>::try_from(sides)
            .map_err(|_| defect("the bead's pair gave other than its two faces"))?;
        // a straight edge between two planes: the wedge as the planar bead's frame takes it
        // (`weld_bead::frame`: each face's direction its normal crossed with the line the
        // bead runs along, on the binormal's side; the same readings, the same expressions,
        // so the same float)
        let flat = |side: &FootSide| {
            matches!(
                side.surface.geometry().kind(),
                crate::surface::surface::p2::SurfaceKind::Plane(_)
            )
        };
        let straight = matches!(curve.kind(), crate::curve::curve::p2::CurveKind::Line(_));
        let planes = straight && flat(&a) && flat(&b);
        if let (true, [(n1, b1), (n2, b2)]) = (planes, into_faces) {
            let at = |t: f64| -> Result<Point3> {
                curve
                    .evaluate(k, interval.evaluate(t), 0, false, false)?
                    .first()
                    .copied()
                    .ok_or_else(|| defect("evaluating the joint edge's curve at an end of its own interval returned no point"))
            };
            let dir = (at(1.0)? - at(0.0)?).unitize()?;
            let into = |n: Vec3, b: Vec3| {
                let across = n.cross(dir);
                (across * across.dot(b).signum()).unitize()
            };
            let (u1, u2) = (into(n1, b1)?, into(n2, b2)?);
            blend.planar = Some(det::atan2(u1.cross(u2).length(), u1.dot(u2)));
        }
        blend.boxes = [a.face, b.face].map(|f| {
            f.and_then(|f| crate::query::api_queries::face_bounding_box(k, target, f, false).ok())
        });
        blend.sides = [a, b];
        let (start, end) = edge::start_end_vertices(target, edge_id)?;
        blend.closed = start.is_some() && start == end;
        Ok(blend)
    }

    /// The foot blend between `face1` of `body1` and `face2` of `body2`, two bodies it only
    /// reads, along `joint`: a piece of the line where the two faces meet (as the faces'
    /// intersection gives it, `intersect_faces` on read-only copies of the bodies), over its
    /// own interval. The faces' surfaces are the supports, in that order.
    ///
    /// Each foot's side is read from its own face: the side `s` of `s (n_i x e')` (`n_i` its
    /// surface's normal, `e'` the joint's tangent) along which the face holds the point
    /// a step of the bead's fit tolerance from the root, at the middle of the joint. Where the face holds both (the
    /// joint runs inside it), the side heading to the other face's outer side, `(n_i x e') .
    /// m_j > 0` (`m_j` that face's outward normal, out of its material); where it holds
    /// neither, the joint is not on the face. Read at 11 stations, its ends included: each
    /// face holds its side's step, and each foot heads to the other face's outer side past
    /// the angle zero (an inside corner). Sampled, the quick refusals: the strip from the
    /// root to each toe is proved on its face by [`FootBlend::toes_on_bodies`], and the rise
    /// between the stations by [`FootBlend::prove_feet`]. A joint whose two ends meet (to
    /// the faces' tolerance) is closed, as an edge with one vertex is ([`FootBlend::of_edge`]).
    ///
    /// (not upstream, #15130: a bead between two separate bodies; [`FootBlend::of_edge`] reads
    /// the sides from one edge's binormals, which two bodies do not share.)
    ///
    /// # Errors
    ///
    /// Native invalid input for the same face of the same body twice, a joint with no
    /// B-spline form in its own parameter, a face with no surface, no face use or no outer
    /// side (its outer face use not on the void: material on both sides), a joint that does
    /// not lie on both faces (off a surface, or neither side of it on the face), a face that
    /// does not hold its side's step all along, and faces that do not meet in an inside
    /// corner all along (an outside or a tangent stretch); [`SolidError::UnsureRegion`] for a
    /// face use on a region the kernel is unsure of (not read as void or material); those of
    /// the evaluations.
    pub fn of_faces(
        k: &Kernel,
        body1: &Brep,
        face1: FaceId,
        body2: &Brep,
        face2: FaceId,
        joint: &Curve,
    ) -> Result<Self> {
        crate::profile::profile_scope!(k, "weld::foot::of_faces");
        if std::ptr::eq(body1, body2) && face1 == face2 {
            return Err(SolidError::invalid_input(
                OP,
                "the same face twice: a joint lies between two faces",
            ));
        }
        let leader = leader_of(joint)?;
        let interval = joint.natural_interval();
        let supports = [(body1, face1), (body2, face2)];
        // the faces' points are classified on a standing copy of each body (`face_holds`
        // takes the part mutably, to classify on a copy where it would make a trim curve), so
        // both bodies are only read
        let copies = std::cell::RefCell::new([
            body1.clone_standing_for_self()?,
            body2.clone_standing_for_self()?,
        ]);
        // the joint is read at the faces' own tolerances: the faces' intersection is fitted at
        // its first face's ([`crate::intersect::api_intersectors::intersect_faces`])
        let mut tol = 1e-9_f64;
        let mut surfaces = Vec::new();
        let mut outward = [1.0_f64; 2];
        // the box round the joint, grown by its own spread: where a split plane's pieces are
        // compared ([`reaching_support`]); the toes are checked on them over their own reach
        let ends = [
            joint.evaluate_point(k, interval.min())?,
            joint.evaluate_point(k, interval.evaluate(0.5))?,
            joint.evaluate_point(k, interval.max())?,
        ];
        let spread = ends
            .iter()
            .flat_map(|a| ends.iter().map(move |b| a.distance(*b)))
            .fold(0.0, f64::max);
        for ((body, face), out) in supports.iter().zip(outward.iter_mut()) {
            tol = tol
                .max(body.tolerance())
                .max(crate::topology::face::p2::tolerance(body, *face)?);
            let surface = body
                .face(*face)?
                .surface
                .clone()
                .ok_or_else(|| SolidError::invalid_input(OP, "a face with no surface"))?;
            // a plane split past the piece the joint lies on reaches on over the pieces
            let zone = tol.max(crate::geom::tol::zone_tol3d(
                k,
                crate::geom::tol::USE_DEFAULT,
            ));
            let surface = reaching_support(
                k,
                body,
                *face,
                surface,
                zone,
                &reach_box(&ends, spread + zone),
            )?;
            let up = crate::topology::face::p2::outer_faceuse(body, *face)?
                .ok_or_else(|| SolidError::invalid_input(OP, "a face with no face use"))?;
            // the face's outer use is the one on a void: the infinite region or a cavity
            // (`outer_faceuse` gives the mate where the upward use is on neither, without
            // asking whether the mate is on a void); material on both sides leaves the face
            // no outer side
            let fu = if on_a_void(body, up)? {
                up
            } else {
                match body.faceuse(up)?.mate {
                    Some(mate) if on_a_void(body, mate)? => mate,
                    _ => {
                        return Err(SolidError::invalid_input(
                            OP,
                            "a face with no outer side (material on both sides)",
                        ));
                    }
                }
            };
            if eu1::faceuse_orientation(body, fu)?
                != crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Same
            {
                *out = -1.0;
            }
            surfaces.push(surface);
        }
        let [s1, s2] = <[Surface; 2]>::try_from(surfaces)
            .map_err(|_| defect("two faces gave other than two surfaces"))?;
        let mut blend = Self::from_parts(leader, interval, [Some(s1), Some(s2)], [1.0, 1.0])?;
        blend.bodies = !std::ptr::eq(body1, body2);
        // the leader's form runs as the joint: the same points at the same parameters
        for t in [interval.min(), interval.evaluate(0.5), interval.max()] {
            let p = joint.evaluate_point(k, t)?;
            if p.distance(blend.curve.evaluate_point(k, t)?) > tol {
                return Err(SolidError::invalid_input(
                    OP,
                    "a joint whose curve's B-spline form runs in another parameter",
                ));
            }
        }
        let mut frames = Vec::new();
        for side in &blend.sides {
            let domain = side.surface.natural_uv_domain_with_nurb(k)?;
            let periods = periods_of(k, &side.surface, &domain)?;
            frames.push((domain, periods));
        }
        // at `t`: the root, and for each support the root's parameters on it, `n_i x e'` and
        // the face's outward normal
        let read = |t: f64| -> Result<Reading> {
            let (root, tangent) = blend.root_at(k, t)?;
            let mut out = [(Point2::new(0.0, 0.0), Vec3::ZERO, Vec3::ZERO); 2];
            for (i, (side, (domain, _))) in blend.sides.iter().zip(&frames).enumerate() {
                // the point is evaluated where it was dropped: a failed evaluation is its own
                // error, not a joint off the face
                let on = match dropped(k, &side.surface, domain, root, None)? {
                    Some(uv) if side.surface.evaluate_point(k, uv)?.distance(root) <= tol => {
                        Some(uv)
                    }
                    _ => None,
                };
                let uv = on.ok_or_else(|| {
                    SolidError::invalid_input(OP, "a joint that does not lie on both faces")
                })?;
                let n = normal_at(k, &side.surface, uv)?.ok_or_else(|| {
                    SolidError::invalid_input(OP, "a face with no normal on the joint")
                })?;
                if let (Some(slot), Some(&o)) = (out.get_mut(i), outward.get(i)) {
                    *slot = (uv, n.cross(tangent), n * o);
                }
            }
            Ok((root, out))
        };
        // whether support `i`'s face holds the point of its surface `SIDE_STEP` from `root`
        // along `dir` (`uv` the root's parameters there)
        let held = |i: usize, root: Point3, uv: Point2, dir: Vec3| -> Result<bool> {
            let (Some(side), Some((domain, periods)), Some(&(_, face))) =
                (blend.sides.get(i), frames.get(i), supports.get(i))
            else {
                return Ok(false);
            };
            let Ok(step) = dir.unitize() else {
                return Ok(false);
            };
            let point = root + step * SIDE_STEP;
            let Some(q) = dropped(k, &side.surface, domain, point, Some(uv))? else {
                return Ok(false);
            };
            // the drop stops at the surface's domain: a step past its rim lands back on the
            // rim (on the face's edge, held), so the step must be where it was dropped from
            // (a curved surface leaves it far nearer than half the step)
            if side.surface.evaluate_point(k, q)?.distance(point) > 0.5 * SIDE_STEP {
                return Ok(false);
            }
            let mut copies = copies.borrow_mut();
            let Some(copy) = copies.get_mut(i) else {
                return Ok(false);
            };
            face_holds(k, copy, face, wrapped(domain, *periods, q))
        };
        // each side from its face at the middle of the joint
        let (root, [(u1, a1, m1), (u2, a2, m2)]) = read(interval.evaluate(0.5))?;
        let mut sides = [1.0_f64; 2];
        for (i, ((uv, a, other), side)) in [(u1, a1, m2), (u2, a2, m1)]
            .into_iter()
            .zip(sides.iter_mut())
            .enumerate()
        {
            *side = match (held(i, root, uv, a)?, held(i, root, uv, a * -1.0)?) {
                (true, false) => 1.0,
                (false, true) => -1.0,
                // the joint runs inside the face: the foot heads to the other face's outer side
                (true, true) => a.dot(other).signum(),
                (false, false) => {
                    return Err(SolidError::invalid_input(
                        OP,
                        "a joint that does not lie on both faces",
                    ));
                }
            };
        }
        // all along: each face holds its side's step, and each foot heads to the other face's
        // outer side, the sine of that heading read against the angle zero; an outside or
        // tangent stretch would bury the bead in a part or close it through the joint
        let [o1, o2] = sides;
        let rise = |a: Vec3, m: Vec3, side: f64| -> Result<f64> {
            Ok(side * a.unitize()?.dot(m.unitize()?))
        };
        for j in 0..=10 {
            let leaves = |(root, [(u1, a1, _), (u2, a2, _)]): Reading| -> Result<bool> {
                Ok(held(0, root, u1, a1 * o1)? && held(1, root, u2, a2 * o2)?)
            };
            let share = f64::from(j) / 10.0;
            let at = read(interval.evaluate(share))?;
            let (root, [(_, a1, m1), (_, a2, m2)]) = at;
            let mut on = leaves(at)?;
            // a face that ends at an angle to the joint has no room for the step square to the joint
            // right at the joint's end: asked ten steps inside it, room for a lean of 84 degrees
            if !on && (j == 0 || j == 10) {
                let inside = |by: f64| interval.evaluate(if j == 0 { by } else { 1.0 - by });
                let speed = blend.root_at(k, inside(1e-3))?.0.distance(root) / 1e-3;
                on = leaves(read(inside((10.0 * SIDE_STEP / speed).min(0.05)))?)?;
            }
            if !on {
                return Err(SolidError::invalid_input(
                    OP,
                    "a face that does not leave the joint on its side all along",
                ));
            }
            if rise(a1, m2, o1)? <= EFF_ZERO_RAD || rise(a2, m1, o2)? <= EFF_ZERO_RAD {
                return Err(SolidError::invalid_input(
                    OP,
                    "a weld bead lies in an inside corner between the faces only, not on an outside or a tangent stretch",
                ));
            }
        }
        for ((side, o), face) in blend.sides.iter_mut().zip(sides).zip([face1, face2]) {
            side.side = o;
            side.face = Some(face);
        }
        blend.boxes = [(body1, face1), (body2, face2)]
            .map(|(b, f)| crate::query::api_queries::face_bounding_box(k, b, f, false).ok());
        let (start, end) = (
            joint.evaluate_point(k, interval.min())?,
            joint.evaluate_point(k, interval.max())?,
        );
        blend.closed = start.distance(end) <= tol;
        Ok(blend)
    }

    /// The blend with its leader carried `by[0]` past its start and `by[1]` past its end along
    /// its own line, on the same supports: a bead's part past a corner's vertex, which the
    /// corner then cuts (an outside corner of three or more beads, mitred:
    /// `solidcore_blend::blend::weld_bead::beads_among`). The supports are planes, so the
    /// stations past the joint are the same plane geometry: each plane's domain (a face's may
    /// end at the face) is grown to hold every point within `reach` (the farthest a foot
    /// stands from the root) of the carried leader, its origin, axes and scales kept, so a
    /// point keeps its parameters. The faces are not read (no toe past the joint is checked
    /// here).
    ///
    /// (not upstream: bead corners, T26.)
    ///
    /// # Errors
    ///
    /// Native invalid input for a length or a reach that is negative or not finite, and for a
    /// joint that is closed or not straight between two planes
    /// ([`FootBlend::straight_between_planes`]); those of the line and of the planes' forms.
    pub fn carried_past(&self, k: &Kernel, by: [f64; 2], reach: f64) -> Result<Self> {
        if !by
            .iter()
            .chain([&reach])
            .all(|b| b.is_finite() && *b >= 0.0)
        {
            return Err(SolidError::invalid_input(
                OP,
                "a bead carried past its joint by a length or a reach that is negative or not finite",
            ));
        }
        if self.closed || !self.straight_between_planes()? {
            return Err(SolidError::invalid_input(
                OP,
                "a bead is carried past its joint only on a straight open joint between two planes",
            ));
        }
        let [before, after] = by;
        let start = self.curve.evaluate_point(k, self.interval.min())?;
        let end = self.curve.evaluate_point(k, self.interval.max())?;
        let dir = (end - start).unitize()?;
        let line = Curve::from(crate::primitive::api_curves::create_line_segment(
            start - dir * before,
            end + dir * after,
        )?);
        let mut carried = self.clone();
        carried.leader = leader_of(&line)?;
        carried.curve = Curve::from(carried.leader.clone());
        carried.interval = line.natural_interval();
        let ends = [start - dir * before, end + dir * after];
        for side in &mut carried.sides {
            if let crate::surface::surface::p2::SurfaceKind::Plane(plane) = side.surface.kind_mut()
            {
                let mut domain = plane.step_uv_domain();
                let scale = plane.uv_scale();
                let (du, dv) = (reach / scale.x.abs(), reach / scale.y.abs());
                for p in ends {
                    let uv = plane.project_point_to_uv_domain(p);
                    domain.add_point(Point2::new(uv.x - du, uv.y - dv));
                    domain.add_point(Point2::new(uv.x + du, uv.y + dv));
                }
                plane.adjust_step_uv_domain(&domain)?;
            }
        }
        Ok(carried)
    }

    /// The blend on the same supports, each plane's domain grown to hold every point within a leg
    /// (the larger of `legs`) of the joint, its origin, axes and scales kept
    /// ([`FootBlend::carried_past`] grows them so too): a plane's domain may end at its face, and
    /// a toe past the face over an opening at its end is a point of the plane all the same. A
    /// curved support ends where its surface does.
    ///
    /// # Errors
    ///
    /// Those of the joint's enclosure and of growing the domains.
    pub fn on_whole_planes(&self, legs: [f64; 2]) -> Result<Self> {
        let joint = crate::blend::fillet_section::certificate::NurbsCurve::of(&self.leader)?;
        let along = point_over(&joint, self.interval.min(), self.interval.max())?;
        let ends = [
            Point3::new(along.x.lo, along.y.lo, along.z.lo),
            Point3::new(along.x.hi, along.y.hi, along.z.hi),
        ];
        let room = reach_box(&ends, legs.into_iter().fold(0.0, f64::max));
        let mut wide = self.clone();
        for side in &mut wide.sides {
            if let crate::surface::surface::p2::SurfaceKind::Plane(plane) = side.surface.kind_mut()
            {
                let mut domain = plane.step_uv_domain();
                for p in room.corners() {
                    domain.add_point(plane.project_point_to_uv_domain(p));
                }
                plane.adjust_step_uv_domain(&domain)?;
            }
        }
        Ok(wide)
    }

    /// A foot blend from its parts, without a part: the leader, its interval, the supports'
    /// surfaces (`None` until set) and their sides. Support surfaces left `None` are planes
    /// through the origin; set them with [`FootBlend::sides`] before any station.
    ///
    /// # Errors
    ///
    /// Native invalid input for a side that is not `+1` or `-1`, or an interval not inside
    /// the leader's knots.
    fn from_parts(
        leader: BSplineCurve,
        interval: Extent1d,
        supports: [Option<Surface>; 2],
        sides: [f64; 2],
    ) -> Result<Self> {
        if !sides.iter().all(|s| *s == 1.0 || *s == -1.0) {
            return Err(SolidError::invalid_input(OP, "a side that is not +1 or -1"));
        }
        let (knots, _) = leader.knots(None)?;
        let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
            return Err(SolidError::invalid_input(OP, "a leader with no knots"));
        };
        let gap = 1e-12 * (1.0 + lo.abs().max(hi.abs()));
        if !(interval.min() >= lo - gap && interval.max() <= hi + gap)
            || interval.min() >= interval.max()
        {
            return Err(SolidError::invalid_input(
                OP,
                "an interval not inside its leader",
            ));
        }
        let plane = || {
            Surface::from(crate::surface::plane::Plane::from_normal(
                Point3::ZERO,
                Vec3::new(0.0, 0.0, 1.0),
            ))
        };
        let [s1, s2] = supports;
        let [o1, o2] = sides;
        Ok(Self {
            edge: None,
            curve: Curve::from(leader.clone()),
            leader,
            interval,
            sides: [
                FootSide {
                    face: None,
                    surface: s1.unwrap_or_else(plane),
                    side: o1,
                },
                FootSide {
                    face: None,
                    surface: s2.unwrap_or_else(plane),
                    side: o2,
                },
            ],
            closed: false,
            bodies: false,
            planar: None,
            boxes: [None, None],
            square_at: [false; 2],
        })
    }

    /// This blend with its bead square at the joint's start, its end, where `at` says: a
    /// corner there, where its bead meets another ([`FootBlend::span_shapes`]).
    #[must_use]
    pub const fn with_square_ends(mut self, at: [bool; 2]) -> Self {
        self.square_at = at;
        self
    }

    /// The shapes at the start and the end of span `j` of `spans` (the weld's spans as the
    /// leader's parameters) for a weld whose spans end as `ends` says: square where two spans
    /// meet across a closed joint's seam ([`FootBlend::meets_across_seam`]) and where the span
    /// reaches a joint end that is a corner ([`FootBlend::with_square_ends`]), `ends` elsewhere. The
    /// build ([`FootBlend::add_span_capped`]'s caller), the toes' check and the ends' fit all
    /// read them here, so they agree.
    #[must_use]
    pub fn span_shapes(&self, spans: &[[f64; 2]], j: usize, ends: [BeadEnd; 2]) -> [BeadEnd; 2] {
        let across = self.meets_across_seam(spans);
        let (a, b) = (self.interval.min(), self.interval.max());
        let gap = 1e-12 * (1.0 + a.abs().max(b.abs()));
        let [square_start, square_end] = self.square_at;
        let Some(&[from, to]) = spans.get(j) else {
            return ends;
        };
        let [start, end] = ends;
        [
            if (across && j == 0) || (square_start && (from - a).abs() <= gap) {
                BeadEnd::Square
            } else {
                start
            },
            if (across && j + 1 == spans.len()) || (square_end && (to - b).abs() <= gap) {
                BeadEnd::Square
            } else {
                end
            },
        ]
    }

    /// The root `e(t)` and the leader's unit tangent there.
    pub(crate) fn root_at(&self, k: &Kernel, t: f64) -> Result<(Point3, Vec3)> {
        let at = self.curve.evaluate(k, t, 1, false, false)?;
        let (Some(&root), Some(&d)) = (at.first(), at.get(1)) else {
            return Err(defect(
                "evaluating the leader at a parameter of its own interval returned no point or no tangent",
            ));
        };
        Ok((root, d.unitize()?))
    }

    /// The angle (radians) between the two supports at the middle of the leader: between the
    /// directions `side (n x e')` each face leaves the root along, as a part's bead reads the angle
    /// between an edge's two faces. (not upstream, #15130: the throat of a bead between two parts,
    /// whose faces share no edge.)
    ///
    /// # Errors
    ///
    /// Native invalid input for a support the middle of the leader does not lie on, or with no
    /// normal there; those of the evaluations.
    pub fn middle_angle(&self, k: &Kernel) -> Result<f64> {
        self.angle_at(k, self.interval.evaluate(0.5))
    }

    /// The least and the greatest angle (radians) between the two supports along the joint,
    /// each with the root it is read at, least first: [`FootBlend::angle_at`] at
    /// [`ANGLE_SAMPLES`] stations evenly over the leader's interval, ends included. Round a
    /// tube on a tube (a saddle) the angle changes all the way round. (not upstream, #24180
    /// W20.)
    ///
    /// shortcut: sampled, not enclosed, so an extreme between two stations reads up to its
    /// change over one step short; enclose it if the reading ever refuses or sizes a bead.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::angle_at`].
    pub fn angle_range(&self, k: &Kernel) -> Result<[(f64, Point3); 2]> {
        let mut range: Option<[(f64, Point3); 2]> = None;
        for i in 0..=ANGLE_SAMPLES {
            let t = self
                .interval
                .evaluate(f64::from(i) / f64::from(ANGLE_SAMPLES));
            let angle = self.angle_at(k, t)?;
            let (root, _) = self.root_at(k, t)?;
            range = Some(match range {
                None => [(angle, root); 2],
                Some([least, most]) => [
                    if angle < least.0 {
                        (angle, root)
                    } else {
                        least
                    },
                    if angle > most.0 { (angle, root) } else { most },
                ],
            });
        }
        range.ok_or_else(|| defect("an angle range read at no station"))
    }

    /// The angle (radians) between the two supports at the leader's parameter `t`, as
    /// [`FootBlend::middle_angle`] reads it at the middle.
    ///
    /// # Errors
    ///
    /// As [`FootBlend::middle_angle`]'s, at `t`.
    pub fn angle_at(&self, k: &Kernel, t: f64) -> Result<f64> {
        let (root, tangent) = self.root_at(k, t)?;
        let mut into = [Vec3::ZERO; 2];
        for (slot, side) in into.iter_mut().zip(&self.sides) {
            let domain = side.surface.natural_uv_domain_with_nurb(k)?;
            let uv = dropped(k, &side.surface, &domain, root, None)?.ok_or_else(|| {
                SolidError::invalid_input(OP, "a joint that does not lie on both faces")
            })?;
            let n = normal_at(k, &side.surface, uv)?.ok_or_else(|| {
                SolidError::invalid_input(OP, "a face with no normal on the joint")
            })?;
            *slot = n.cross(tangent) * side.side;
        }
        let [a, b] = into;
        // from the sine and the cosine, so no rounding past 1 needs a clamp
        Ok(det::atan2(a.cross(b).length(), a.dot(b)))
    }

    /// The root at the middle of the leader, where [`FootBlend::middle_angle`] reads the angle.
    /// (not upstream, #28032: the point a weld reads its parts' thickness at, on the stretch two
    /// parts' faces really meet along, where a part ends before the other's edge does.)
    ///
    /// # Errors
    ///
    /// Those of the evaluation.
    pub fn middle_root(&self, k: &Kernel) -> Result<Point3> {
        self.root_at(k, self.interval.evaluate(0.5))
            .map(|(root, _)| root)
    }

    /// Support `i`'s foot at the root `root` (tangent `tangent`) at the leg `z`: from the
    /// root's direction into the face, and, where that misses, from `near`'s foot (the
    /// previous station's). The foot, its parameters and the root's, or why it was missed.
    #[allow(clippy::too_many_arguments)]
    fn foot(
        &self,
        k: &Kernel,
        i: usize,
        root: Point3,
        tangent: Vec3,
        z: f64,
        near: Option<&FootStation>,
    ) -> Result<std::result::Result<(Point3, Point2, Point2), MissKind>> {
        let Some(side) = self.sides.get(i) else {
            return Ok(Err(MissKind::Stage));
        };
        let surface = &side.surface;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let near_root = near.and_then(|s| s.root_uv.get(i).copied());
        let near_foot = near.and_then(|s| s.uv.get(i).copied());
        let Some(root_uv) = dropped(k, surface, &domain, root, near_root)? else {
            return Ok(Err(MissKind::Stage));
        };
        let Some(n) = normal_at(k, surface, root_uv)? else {
            return Ok(Err(MissKind::Stage));
        };
        let b = n.cross(tangent) * side.side;
        let Ok(b) = (b - tangent * b.dot(tangent)).unitize() else {
            return Ok(Err(MissKind::Stage));
        };
        // to rounding: the feet are exact at their stations
        let tol = 1e-11 * (1.0 + root.max_dimension() + z);
        let mut starts: Vec<Option<Point2>> =
            vec![dropped(k, surface, &domain, root + b * z, Some(root_uv))?];
        // the retry: from the previous station's foot
        if let Some(uv) = near_foot {
            starts.push(Some(uv));
        }
        let mut miss: Option<MissKind> = None;
        for start in starts {
            let Some(uv) = start else {
                miss = miss.or(Some(MissKind::Stage));
                continue;
            };
            match newton(k, surface, &domain, root, tangent, b, z, uv, tol)? {
                Newton::Found(p, w) => return Ok(Ok((p, w, root_uv))),
                Newton::WrongSide | Newton::Singular => miss = Some(MissKind::NoToe),
                // stopped on the edge of the support's domain: the support ends within the leg,
                // unless the foot lies past that edge by no more than the root is off the
                // support ([`rim_foot`])
                Newton::NotConverged { uv, .. }
                    if on_rim(&domain, periods_of(k, surface, &domain)?, uv) =>
                {
                    let edge = RimEdge {
                        domain: &domain,
                        root,
                        root_uv,
                        tangent,
                        b,
                        z,
                        tol,
                    };
                    let support = ProofSupport::of(k, surface)?;
                    if let Some((p, w)) = rim_foot(k, surface, support.as_ref(), &edge, uv)? {
                        return Ok(Ok((p, w, root_uv)));
                    }
                    miss = Some(MissKind::NoToe);
                }
                Newton::NotConverged { residual, step, .. } => {
                    if !matches!(miss, Some(MissKind::NoToe)) {
                        miss = Some(MissKind::NotConverged {
                            residual,
                            step,
                            tolerance: tol,
                        });
                    }
                }
            }
        }
        Ok(Err(miss.unwrap_or(MissKind::Stage)))
    }

    /// The station at the leader's parameter `t` with the legs `legs` (support 1's, support
    /// 2's), each foot from the root's direction into its face, and from `near`'s feet where
    /// that misses; or the miss.
    fn try_station(
        &self,
        k: &Kernel,
        t: f64,
        legs: [f64; 2],
        near: Option<&FootStation>,
    ) -> Result<std::result::Result<FootStation, Miss>> {
        let (root, tangent) = self.root_at(k, t)?;
        let mut feet = [Point3::ZERO; 2];
        let mut uv = [Point2::new(0.0, 0.0); 2];
        let mut root_uv = [Point2::new(0.0, 0.0); 2];
        for (i, &z) in legs.iter().enumerate() {
            match self.foot(k, i, root, tangent, z, near)? {
                Ok((p, w, r)) => {
                    if let (Some(f), Some(u), Some(q)) =
                        (feet.get_mut(i), uv.get_mut(i), root_uv.get_mut(i))
                    {
                        (*f, *u, *q) = (p, w, r);
                    }
                }
                Err(kind) => return Ok(Err(Miss::Foot { t, side: i, kind })),
            }
        }
        Ok(Ok(FootStation {
            t,
            root,
            tangent,
            feet,
            uv,
            root_uv,
        }))
    }

    /// Support `i`'s foot at the leader's parameter `t` (root `root`, tangent `tangent`) at
    /// the leg `z`, solved from the piece of `pieces` that covers `t`: the side's pieces as
    /// its proof left them ([`FootBlend::prove_work`]), on the form `form`. Newton starts at
    /// the piece's path there, where the proof holds the foot, and the foot it finds is
    /// checked against the box the proof holds the foot in (the path plus the correction's
    /// box, enclosed on the form): within the solve's rounding of it, `1e-8 (1 + the root's
    /// size + z)`. The foot, its parameters and the root's, as [`FootBlend::foot`] gives
    /// them. A miss is never "no toe": the proof has the foot in that box, so a solve that
    /// does not converge is [`MissKind::NotConverged`], and no covering piece, the other
    /// side, a singular point or a foot off the box is [`MissKind::NotProved`].
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosure.
    #[allow(clippy::too_many_arguments)]
    fn piece_foot(
        &self,
        k: &Kernel,
        i: usize,
        form: &ProofSupport,
        pieces: &[SidePiece],
        root: Point3,
        tangent: Vec3,
        t: f64,
        z: f64,
        near: Option<&FootStation>,
    ) -> Result<std::result::Result<(Point3, Point2, Point2), MissKind>> {
        let Some(side) = self.sides.get(i) else {
            return Ok(Err(MissKind::Stage));
        };
        let surface = &side.surface;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let near_root = near.and_then(|s| s.root_uv.get(i).copied());
        let near_foot = near.and_then(|s| s.uv.get(i).copied());
        let Some(root_uv) = dropped(k, surface, &domain, root, near_root)? else {
            return Ok(Err(MissKind::Stage));
        };
        let Some(n) = normal_at(k, surface, root_uv)? else {
            return Ok(Err(MissKind::Stage));
        };
        let b = n.cross(tangent) * side.side;
        let Ok(b) = (b - tangent * b.dot(tangent)).unitize() else {
            return Ok(Err(MissKind::Stage));
        };
        let size = 1.0 + root.max_dimension() + z;
        // to rounding, as a searched foot is solved
        let tol = 1e-11 * size;
        let off = MissKind::NotProved {
            tolerance: 1e-8 * size,
        };
        let Some(piece) = pieces.iter().find(|p| t <= p.to).filter(|p| t >= p.from) else {
            return Ok(Err(off));
        };
        // the box the proof holds the foot in at `t`, on the form, and its points
        let dt = Ivl::from(t) - Ivl::from(0.5 * (piece.from + piece.to));
        let [m0, m1] = piece.path.mid.map(Ivl::from);
        let [s0, s1] = piece.path.slope.map(Ivl::from);
        let [h0, h1] = piece.path.held;
        let Some(held) = form.partials([m0 + s0 * dt + h0, m1 + s1 * dt + h1], 0)? else {
            return Ok(Err(off));
        };
        let held = held.at(0, 0);
        let (middle, _) = ivl_mid(held);
        let Some(start) = dropped(k, surface, &domain, middle, near_foot.or(Some(root_uv)))? else {
            return Ok(Err(MissKind::Stage));
        };
        match newton(k, surface, &domain, root, tangent, b, z, start, tol)? {
            Newton::Found(p, w) if ivl_gap(held, p) <= 1e-8 * size => Ok(Ok((p, w, root_uv))),
            Newton::Found(..) | Newton::WrongSide | Newton::Singular => Ok(Err(off)),
            // stopped on the edge of the support's domain, the foot past it by no more than
            // the root is off the support ([`rim_foot`]), and within the proof's box
            Newton::NotConverged { uv, .. }
                if on_rim(&domain, periods_of(k, surface, &domain)?, uv) =>
            {
                let edge = RimEdge {
                    domain: &domain,
                    root,
                    root_uv,
                    tangent,
                    b,
                    z,
                    tol,
                };
                match rim_foot(k, surface, Some(form), &edge, uv)? {
                    Some((p, w)) if ivl_gap(held, p) <= 1e-8 * size => Ok(Ok((p, w, root_uv))),
                    _ => Ok(Err(off)),
                }
            }
            Newton::NotConverged { residual, step, .. } => Ok(Err(MissKind::NotConverged {
                residual,
                step,
                tolerance: tol,
            })),
        }
    }

    /// The station at the leader's parameter `t` with the legs `legs`, each foot solved from
    /// its side's proved pieces (`proved`: the supports' forms and each side's pieces,
    /// [`FootBlend::piece_foot`]); a side whose support has no form is not proved and its
    /// foot is searched as [`FootBlend::try_station`] searches it. The station, or the miss.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn proved_station(
        &self,
        k: &Kernel,
        t: f64,
        legs: [f64; 2],
        proved: ProvedFeet<'_>,
        near: Option<&FootStation>,
    ) -> Result<std::result::Result<FootStation, Miss>> {
        let (root, tangent) = self.root_at(k, t)?;
        let (forms, sides) = proved;
        let mut feet = [Point3::ZERO; 2];
        let mut uv = [Point2::new(0.0, 0.0); 2];
        let mut root_uv = [Point2::new(0.0, 0.0); 2];
        for (i, &z) in legs.iter().enumerate() {
            let made = match (forms.get(i).and_then(Option::as_ref), sides.get(i)) {
                (Some(form), Some(pieces)) => {
                    self.piece_foot(k, i, form, pieces, root, tangent, t, z, near)?
                }
                _ => self.foot(k, i, root, tangent, z, near)?,
            };
            match made {
                Ok((p, w, r)) => {
                    if let (Some(f), Some(u), Some(q)) =
                        (feet.get_mut(i), uv.get_mut(i), root_uv.get_mut(i))
                    {
                        (*f, *u, *q) = (p, w, r);
                    }
                }
                Err(kind) => return Ok(Err(Miss::Foot { t, side: i, kind })),
            }
        }
        Ok(Ok(FootStation {
            t,
            root,
            tangent,
            feet,
            uv,
            root_uv,
        }))
    }

    /// The supports' NURBS forms, each `None` where a support has none: what the feet's
    /// proof runs on, and with a segment's proved pieces what its net's stations are solved
    /// from ([`ProvedFeet`]).
    ///
    /// # Errors
    ///
    /// Those of the forms.
    fn proof_forms(&self, k: &Kernel) -> Result<[Option<ProofSupport>; 2]> {
        let [one, two] = &self.sides;
        Ok([
            ProofSupport::of(k, &one.surface)?,
            ProofSupport::of(k, &two.surface)?,
        ])
    }

    /// The station at the leader's parameter `t` with the legs `legs` (support 1's, support
    /// 2's): each foot on its support, in the plane square to the leader through the root, at
    /// its leg's distance from the root, on the branch that leaves the root along the face
    /// (from the previous station `near`'s feet where the root's direction misses).
    ///
    /// # Errors
    ///
    /// Native invalid input for a leg that is not finite and positive; the typed failures of
    /// a foot not found (no toe at the leg, with no fit: [`FootBlend::section_face`] names
    /// one; a Newton that does not converge; a defect); those of the evaluations.
    pub fn station(
        &self,
        k: &Kernel,
        t: f64,
        legs: [f64; 2],
        near: Option<&FootStation>,
    ) -> Result<FootStation> {
        check_legs(legs)?;
        match self.try_station(k, t, legs, near)? {
            Ok(s) => Ok(s),
            Err(miss) => {
                let whole = [[self.interval.min(), self.interval.max()]];
                let miss = self.decided(k, miss, &whole, LegLaw::whole(legs))?;
                Err(self.miss_error(miss, None).into_error())
            }
        }
    }

    /// The failure of `miss`, with `fit` (the size that builds) where one was found.
    fn miss_error(&self, miss: Miss, fit: Option<f64>) -> Failure {
        let edge = self.edge.map(TargetEdge::of_target);
        let site = |at: Option<Point3>| Site {
            edge,
            at,
            ..Site::default()
        };
        match miss {
            Miss::Foot { t, kind, side } => {
                let at = self.root_at_or_none(t);
                match kind {
                    MissKind::NoToe => {
                        // a face id alone does not say which of two bodies it is a face of
                        let face = self
                            .sides
                            .get(side)
                            .and_then(|s| s.face)
                            .filter(|_| !self.bodies)
                            .map(crate::error::TargetFace::of_target);
                        let f = Failure::new(
                            OP,
                            BlendFailure::NoRoom(
                                crate::error::blend::NoRoomReason::NoToeAtLeg,
                            ),
                        )
                        .or_at(Site { face, ..site(at) });
                        match fit {
                            Some(size) => f.with_fit(Fit::closed(size, FitMeasure::Leg, Bound::AtMost, edge)),
                            None => f,
                        }
                    }
                    MissKind::NotConverged {
                        residual,
                        step,
                        tolerance,
                    } => Failure::new(
                        OP,
                        BlendFailure::StationDidNotConverge {
                            s: t,
                            residual: Some(residual),
                            tolerance,
                            step: Some(step),
                            iterations: u32::try_from(NEWTON_STEPS).ok(),
                        },
                    )
                    .or_at(site(at)),
                    MissKind::NotProved { tolerance } => Failure::new(
                        OP,
                        BlendFailure::StationDidNotConverge {
                            s: t,
                            residual: None,
                            tolerance,
                            step: None,
                            iterations: u32::try_from(NEWTON_STEPS).ok(),
                        },
                    )
                    .or_at(site(at)),
                    MissKind::Stage => Failure::new(OP, BlendFailure::Defect { why: "placing a foot found no root of the leader on its support, no normal or binormal there, or no start for the foot's solve, though the leader runs on both supports" }).or_at(site(at)),
                }
            }
            Miss::Cuts { root, measure, .. } => {
                let f = Failure::new(
                    OP,
                    BlendFailure::NoRoom(crate::error::blend::NoRoomReason::BeadCutsFace),
                )
                .or_at(site(Some(root)));
                match fit {
                    Some(size) => f.with_fit(Fit::closed(size, measure, Bound::AtMost, edge)),
                    None => f,
                }
            }
        }
    }

    /// The root at `t`, where the leader evaluates there.
    fn root_at_or_none(&self, t: f64) -> Option<Point3> {
        self.leader.evaluate_point(t).ok()
    }

    /// The station at `t` that holds support `i`'s foot at the leg `z` (from `near`'s foot
    /// where the root's direction misses), or why that foot is missed. Its other side is a
    /// copy of this one's and is not a foot: only side `i` of it is to be read.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn side_station(
        &self,
        k: &Kernel,
        i: usize,
        t: f64,
        z: f64,
        near: Option<&FootStation>,
    ) -> Result<std::result::Result<FootStation, MissKind>> {
        let (root, tangent) = self.root_at(k, t)?;
        Ok(self
            .foot(k, i, root, tangent, z, near)?
            .map(|(p, w, r)| FootStation {
                t,
                root,
                tangent,
                feet: [p; 2],
                uv: [w; 2],
                root_uv: [r; 2],
            }))
    }

    /// A leg on support `i`, up to `legs`' own there, at which that side's feet are proved
    /// over every one of the segments `segments` ([`FootBlend::prove_side`], with the other
    /// leg as `legs` has it). That is the proof the build runs on the same segments
    /// ([`FootBlend::prove_feet`]), and it reads nothing but the segment, the side and the
    /// legs: a bead at the leg named is not refused for that side's feet or their proof.
    ///
    /// First the largest leg that finds its toes at the stations the size is searched at
    /// ([`FootBlend::check_stations`] of the segments, each segment's own
    /// [`FootBlend::proof_stations`], and `at`, where a foot was missed): the leg asked where
    /// it does, else halved down from it until the bracket is `1e-7 (1 + hi)` wide, `hi` its
    /// upper end (`FIT_STEPS`). That leg where the side is proved at it; else halved down from
    /// it on proved, at most [`PROVED_LEG_STEPS`] times and to a bracket of a thousandth of
    /// its upper end. Whether a side is proved need not grow with the leg, so the leg named
    /// is a proved one and not always the largest. `None` where no leg finds its toes or
    /// none tried is proved: no size is named, and none is claimed to be too small to build
    /// (that would rest on the feet missed at the stations tried, which are samples).
    ///
    /// The other side is not made or read: a size is its own side's.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn leg_fit(
        &self,
        k: &Kernel,
        i: usize,
        segments: &[[f64; 2]],
        at: Option<f64>,
        legs: [f64; 2],
    ) -> Result<Option<f64>> {
        let Some(&z) = legs.get(i) else {
            return Ok(None);
        };
        let mut ts = self.check_stations(segments)?;
        for &[a, b] in segments {
            ts.extend(self.proof_stations(a, b)?);
        }
        ts.extend(at);
        ts.sort_by(f64::total_cmp);
        ts.dedup();
        let found = |leg: f64| -> Result<bool> {
            let mut near: Option<FootStation> = None;
            for &t in &ts {
                match self.side_station(k, i, t, leg, near.as_ref())? {
                    Ok(s) => near = Some(s),
                    Err(_) => return Ok(false),
                }
            }
            Ok(true)
        };
        let proved = |leg: f64| -> Result<bool> {
            let mut trial = legs;
            if let Some(own) = trial.get_mut(i) {
                *own = leg;
            }
            for &segment in segments {
                if self.prove_side(k, i, trial, segment)?.is_err() {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        let top = if found(z)? {
            z
        } else {
            // the bracket's width, `LEG_FIT_BRACKET` of its upper end (and of 1, for legs
            // below it)
            let (mut lo, mut hi) = (0.0_f64, z);
            for _ in 0..FIT_STEPS {
                if hi - lo <= LEG_FIT_BRACKET * (1.0 + hi) {
                    break;
                }
                let mid = 0.5 * (lo + hi);
                if found(mid)? {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        if top <= 0.0 {
            return Ok(None);
        }
        if proved(top)? {
            return Ok(Some(top));
        }
        let (mut lo, mut hi) = (0.0_f64, top);
        for _ in 0..PROVED_LEG_STEPS {
            if hi - lo <= PROVED_LEG_BRACKET * hi {
                break;
            }
            let mid = 0.5 * (lo + hi);
            if proved(mid)? {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Ok((lo > 0.0).then_some(lo))
    }

    /// The least sagitta bound (concave or convex as `sagitta`'s sign) over the stations at
    /// `ts` with the legs `legs`, each station from the one before; stations not made are
    /// skipped. Infinite where none is made.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn sagitta_fit(&self, k: &Kernel, ts: &[f64], legs: [f64; 2], sagitta: f64) -> Result<f64> {
        let mut least = f64::INFINITY;
        let mut near: Option<FootStation> = None;
        for &t in ts {
            if let Ok(s) = self.try_station(k, t, legs, near.as_ref())? {
                least = least.min(self.station_bound(k, &s, FacePart::arc(sagitta))?);
                near = Some(s);
            }
        }
        Ok(least)
    }

    /// The open bound on `|sagitta|` at the station `s`, `c` the chord and `beta_i` the angle
    /// at foot `i` between the chord and the face's direction back towards the root in the
    /// station's plane ([`FootBlend::arc_bound`] says which):
    ///
    /// - concave, `(c / 2) tan(min(beta_i) / 2)`
    ///   ([`crate::surface::procedural_blend::bead::sagitta_bound`]);
    /// - convex, the overhang bound `(c / 2) tan((pi / 2 - max(beta_i)) / 2)`
    ///   ([`crate::surface::procedural_blend::bead::overhang_bound`]; 0 where a toe is square
    ///   or obtuse): below it the arc leaves each toe on the root's side of the face's normal
    ///   there, so it does not lean back over the face past the toe;
    /// - convex on a straight edge between two planes, the planar bead's own, `(c / 2)
    ///   tan((pi - max(beta_i)) / 2)`, which lets the arc lean past its toe (the bead there
    ///   is the planar bead's, unchanged).
    ///
    /// The angle at a foot only says how the arc leaves the foot: an arc is bounded so only
    /// on supports where that is proved enough ([`FootBlend::arc_unproved`]); the planar
    /// bead's convex arc is not gated. On any other support the angle is first moved by as
    /// much as the support's section turns round the foot ([`FootBlend::station_turns`]):
    /// less for a concave arc, more for a convex one.
    ///
    /// For half `i` of a face of two ([`FacePart`]) the bound is [`half_bound`]'s over the
    /// half-chord `c / 2`: the same law at its own toe `beta_i`, the other face's line (through
    /// the root and the other foot, at the angle the chord makes with it there; where the walls
    /// turn, at that foot's own angle moved by its turn) and the half circle; it is gated as an arc
    /// of its sign is.
    ///
    /// # Errors
    ///
    /// [`crate::error::blend::WeldGap::ConcaveNotProved`] or
    /// [`crate::error::blend::WeldGap::ConvexNotProved`], naming the edge, the face and the
    /// foot, for an arc on a support where the bound is not proved; those of the
    /// evaluations; a defect where a face's normal is not defined at its foot.
    fn station_bound(&self, k: &Kernel, s: &FootStation, part: FacePart) -> Result<f64> {
        let [a, b] = s.feet;
        let arc = self.arc_bound(part.sagitta);
        let gated = match arc {
            ArcBound::Concave => true,
            ArcBound::Overhang => part.sagitta > 0.0,
            ArcBound::Lean => false,
        };
        // the support the bound at the feet is not proved on, and how far the sections turn
        let mut turned = None;
        if gated {
            if let Some(i) = self.arc_unproved(k, s)? {
                let Some(turns) = self.station_turns(k, s)? else {
                    return Err(self.arc_gap(part, s, i));
                };
                turned = Some((i, turns));
            }
        }
        let mut toes = [0.0_f64; 2];
        for (i, (toe, other)) in toes.iter_mut().zip([b, a]).enumerate() {
            let (Some(side), Some(&uv), Some(&foot)) =
                (self.sides.get(i), s.uv.get(i), s.feet.get(i))
            else {
                return Err(defect(
                    "a station lacked the side, the foot or the foot's parameters of one of its two supports, though every station is built with both",
                ));
            };
            let n = normal_at(k, &side.surface, uv)?.ok_or_else(|| {
                defect("the support's surface had no normal at a foot just solved on it")
            })?;
            let mut d = n.cross(s.tangent);
            if d.dot(s.root - foot) < 0.0 {
                d *= -1.0;
            }
            let c = other - foot;
            *toe = det::atan2(c.cross(d).length(), c.dot(d));
        }
        if let Some((i, turns)) = turned {
            let mut clear = true;
            for (toe, turn) in toes.iter_mut().zip(turns) {
                let [towards, away] = turn.map(|half| 2.0 * det::atan(half));
                // the root's side of the chord holds the whole section, and a convex arc's
                // foot stays below square
                clear &= *toe > towards;
                if arc == ArcBound::Concave {
                    // and none beyond the foot comes round to the chord
                    clear &= *toe + away < core::f64::consts::PI;
                    *toe -= towards;
                } else {
                    *toe += away;
                    clear &= *toe < core::f64::consts::FRAC_PI_2;
                }
            }
            if !clear {
                return Err(self.arc_gap(part, s, i));
            }
        }
        let chord = b.distance(a);
        let Some(i) = part.half else {
            return Ok(match arc {
                ArcBound::Concave => sagitta_bound(chord, toes, -1.0),
                ArcBound::Lean => sagitta_bound(chord, toes, 1.0),
                ArcBound::Overhang => overhang_bound(chord, toes),
            });
        };
        let half = chord / 2.0;
        let [t1, t2] = toes;
        let (own, foot, other) = if i == 0 { (t1, a, b) } else { (t2, b, a) };
        let own = match arc {
            ArcBound::Concave => half_sagitta_bound(half, own, -1.0),
            ArcBound::Lean => half_sagitta_bound(half, own, 1.0),
            ArcBound::Overhang => overhang_bound(half, [own; 2]),
        };
        // the angle at the other foot between the chord and the line to the root; where the walls
        // turn, the angle of the wall itself there, already moved by its turn
        let gamma = if turned.is_some() {
            if i == 0 {
                t2
            } else {
                t1
            }
        } else {
            let (c, to_root) = (foot - other, s.root - other);
            det::atan2(c.cross(to_root).length(), c.dot(to_root))
        };
        Ok(half_bound(own, half, gamma, part.sagitta))
    }

    /// Which bound a sagitta of this sign takes on this joint ([`ArcBound`]): a concave arc's;
    /// a convex arc's overhang bound; on a straight edge between two planes the planar bead's
    /// convex bound, which lets the arc lean past its toe.
    fn arc_bound(&self, sagitta: f64) -> ArcBound {
        if sagitta < 0.0 {
            ArcBound::Concave
        } else if self.planar.is_some() {
            ArcBound::Lean
        } else {
            ArcBound::Overhang
        }
    }

    /// The refusal of the part `part` of a bead's face at the station `s`, its arc not proved
    /// clear of support `i`: the edge, the face and the foot named.
    fn arc_gap(&self, part: FacePart, s: &FootStation, i: usize) -> SolidError {
        use crate::error::blend::WeldGap;
        let gap = if part.sagitta < 0.0 {
            WeldGap::ConcaveNotProved
        } else {
            WeldGap::ConvexNotProved
        };
        Failure::new(OP, BlendFailure::WeldNotBuilt(gap))
            .or_at(Site {
                edge: self.edge.map(TargetEdge::of_target),
                face: self
                    .sides
                    .get(i)
                    .and_then(|side| side.face)
                    .map(crate::error::TargetFace::of_target),
                at: s.feet.get(i).copied(),
                ..Site::default()
            })
            .into_error()
    }

    /// Whether support `i` is a plane: its section is its own tangent, everywhere.
    fn is_plane(&self, i: usize) -> bool {
        use crate::surface::surface::p2::SurfaceKind;
        self.sides
            .get(i)
            .is_some_and(|side| matches!(side.surface.geometry().kind(), SurfaceKind::Plane(_)))
    }

    /// Whether the other foot at the station `s` lies off support `i`'s tangent plane at its
    /// foot, strictly, on the side the other face leaves the root on (the corner is an inside
    /// one).
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn faces_bead(&self, k: &Kernel, s: &FootStation, i: usize) -> Result<bool> {
        let (Some(side), Some(across)) = (self.sides.get(i), self.sides.get(1 - i)) else {
            return Ok(false);
        };
        let (Some(&uv), Some(&root_uv), Some(&across_uv), Some(&foot), Some(&other)) = (
            s.uv.get(i),
            s.root_uv.get(i),
            s.root_uv.get(1 - i),
            s.feet.get(i),
            s.feet.get(1 - i),
        ) else {
            return Ok(false);
        };
        let (Some(n), Some(at_root), Some(m)) = (
            normal_at(k, &side.surface, uv)?,
            normal_at(k, &side.surface, root_uv)?,
            normal_at(k, &across.surface, across_uv)?,
        ) else {
            return Ok(false);
        };
        // the other face's direction from the root, and the other foot, off the support on
        // one side (a NaN is not)
        let rise = at_root.dot(m.cross(s.tangent) * across.side);
        Ok(rise * n.dot(other - foot) > 0.0)
    }

    /// The first support, if any, on which an arc at the station `s` (concave, or convex
    /// below the overhang bound) is not proved clear of the support by the bound at its feet
    /// alone ([`FootBlend::station_bound`]): there the section's turn round the foot is
    /// asked too ([`FootBlend::station_turns`]). The bound is enough where, in the station's plane, the
    /// support's section lies on the material's side of its own tangent at the foot and the
    /// other foot on the bead's side of that tangent: below the bound the arc leaves the foot
    /// into the bead's side, it ends there, and a circle meets a line twice at most, so it
    /// stays there, off the section. That is the whole section, so the arc meets the support
    /// at its foot alone: between the root and the toe (a support that bulges towards the
    /// bead there stays under its tangent at the toe), and beyond the toe, where a convex arc
    /// could otherwise be met by a support that comes back over the toe's normal. A plane's
    /// section is that tangent, and the bead's side of a
    /// plane is the side the other face leaves the root on (the corner is an inside one):
    /// the other foot is checked to lie on it, strictly, as a curved other support can come
    /// back through the plane's level within its leg. On the outside of a
    /// cylinder, a cone or a sphere the section bounds the convex region the plane cuts
    /// from the solid inside, which lies on one side of each of its tangents; the other foot
    /// is checked against the tangent plane at the foot. Any other support is not proved so:
    /// the inside of a cylinder, a cone or a sphere, a torus, a free-form face. There a
    /// section that curves towards the bead more tightly near the foot than the arc does
    /// comes back into the arc between the foot and the root, though the arc leaves the foot
    /// off the face; and beyond the foot it rises on the bead's side, where it can come back
    /// across the toe's normal into a convex arc (a bore's section in an oblique station
    /// plane, a trough).
    ///
    /// This is the support's own surface. A face that stands over the bead beyond the
    /// support's edge is looked for apart ([`FootBlend::toe_normals_clear`]).
    ///
    /// The bead's side of a support is the side of its tangent plane at the root on which the
    /// other foot lies; it is on the outside where neither of the surface's normal
    /// curvatures along its parameter lines at the foot turns towards that side (on a
    /// cylinder, a cone and a sphere every normal curvature has one sign).
    ///
    /// This reads one station. Between the check stations the other foot is enclosed off the
    /// tangent plane at the foot ([`toe_bound_over`], over every part of the span): it
    /// crosses no tangent plane there, so it stays on the outside it is on at the stations.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn arc_unproved(&self, k: &Kernel, s: &FootStation) -> Result<Option<usize>> {
        use crate::surface::surface::p2::SurfaceKind;
        for (i, side) in self.sides.iter().enumerate() {
            let (Some(&uv), Some(&root_uv), Some(&foot), Some(&other)) = (
                s.uv.get(i),
                s.root_uv.get(i),
                s.feet.get(i),
                s.feet.get(1 - i),
            ) else {
                return Ok(Some(i));
            };
            match side.surface.geometry().kind() {
                SurfaceKind::Plane(_) => {
                    if !self.faces_bead(k, s, i)? {
                        return Ok(Some(i));
                    }
                    continue;
                }
                SurfaceKind::Cone(cone) if cone.is_cylinder() => {
                    if let Some(clear) = self.ruling_clear(k, s, i, cone)? {
                        if !clear {
                            return Ok(Some(i));
                        }
                        continue;
                    }
                }
                SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) => {}
                _ => return Ok(Some(i)),
            }
            // the bead's side at the root, carried to the foot by the surface's own normal
            let Some(at_root) = normal_at(k, &side.surface, root_uv)? else {
                return Ok(Some(i));
            };
            let towards = if at_root.dot(other - s.root) < 0.0 {
                -1.0
            } else {
                1.0
            };
            let d = side
                .surface
                .evaluate(k, uv, 2, 2, EvaluateFlags::default())?;
            let (Some(&du), Some(&dv), Some(&duu), Some(&dvv)) = (
                d.get(1).and_then(|r| r.first()),
                d.first().and_then(|r| r.get(1)),
                d.get(2).and_then(|r| r.first()),
                d.first().and_then(|r| r.get(2)),
            ) else {
                return Ok(Some(i));
            };
            let Ok(n) = du.cross(dv).unitize() else {
                return Ok(Some(i));
            };
            let n = n * towards;
            // the normal curvatures along u and along v, towards the bead where positive
            let (ku, kv) = (duu.dot(n) / du.dot(du), dvv.dot(n) / dv.dot(dv));
            let rounding = 1e-9 * ku.abs().max(kv.abs());
            let outside = ku <= rounding && kv <= rounding;
            // (a NaN is not clear)
            let clear = (other - foot).dot(n) > 0.0;
            if !outside || !clear {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    /// How far each support's section turns round its foot at the station `s`
    /// ([`ProofSupport::section_turns`]: the tangents of half the largest angles, towards the
    /// bead and away from it; 0 on a plane), for an arc on supports of any shape. In the
    /// station's plane let `e` be the root, `F` a foot, `c` the chord to the other foot, `β`
    /// the angle at `F` between `c` and the section's tangent towards the root, and `β - τ` to
    /// `β + α` the angles between `c` and the lines from `F` to every point of the section in
    /// a box round it (the root among them), with `0 < β - τ`. The arc leaves `F` at the angle
    /// `φ` from `c`, `|sagitta| = (|c| / 2) tan(φ / 2)`.
    ///
    /// - Concave, `φ < β - τ` and `β + α < π` at both feet: from `F` every point of the arc is
    ///   seen between `c` and `φ`, every point of the section on the root's side of `F` at
    ///   `β - τ` or more, and every one behind `F` at `β + α - π` or less, on the other side of
    ///   `c`: none is both. The root is among those points, so the arc lies in the triangle of
    ///   the root and the two feet.
    /// - Convex, `φ < π / 2 - (β + α)` at both feet: from `F` the arc is seen past `c`, away
    ///   from the root, and the section on the root's side of `c`, or behind `F` at more than
    ///   `φ` from it. The distance from the root falls as the arc leaves either foot (`φ` and
    ///   the root's angle are under a right angle together), and on a circle's arc it has one
    ///   least value and no greatest between two such ends: the arc is no farther from the
    ///   root than the longer leg.
    ///
    /// A half of a face of two holds the same at its own foot. From the other foot, on its chord
    /// too, a concave half stays clear of every line at `β - τ` or more, and a convex one of the
    /// section beyond that foot, at `π - (β + α)` or more on the other side ([`other_face_bound`]
    /// at the moved angle). It is less than a half turn, so no farther from the root than its ends.
    ///
    /// Either way the arc lies in the corner between the two feet as the root sees them, no
    /// farther than the longer leg (to the gap between the root and the support, far inside
    /// the fit tolerance the search adds). That the support has no other point there, outside
    /// the box, is proved over the span ([`FootBlend::sheets_clear`]), as the turns are
    /// ([`FootBlend::turn_pieces`]); this reads one station. `None` where it is not proved: a
    /// support with no form or one not near it ([`ProofSupport`]), a foot on the wrong side ([`FootBlend::faces_bead`]), or a turn not
    /// enclosed.
    ///
    /// [`other_face_bound`]: crate::surface::procedural_blend::bead::other_face_bound
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn station_turns(&self, k: &Kernel, s: &FootStation) -> Result<Option<[[f64; 2]; 2]>> {
        use crate::blend::fillet_section::certificate::NurbsCurve;
        let leader = NurbsCurve::of(&self.leader)?;
        let [a, b] = s.feet;
        let (leg1, leg2) = (a.distance(s.root), b.distance(s.root));
        let reach = leg1.max(leg2);
        let feet = [(a, b - a, leg1), (b, a - b, leg2)];
        let mut turns = [[0.0_f64; 2]; 2];
        for (i, ((side, turn), (foot, across, leg))) in
            self.sides.iter().zip(&mut turns).zip(feet).enumerate()
        {
            if !self.faces_bead(k, s, i)? {
                return Ok(None);
            }
            if self.is_plane(i) {
                continue;
            }
            let Some(form) = ProofSupport::of(k, &side.surface)?.filter(|form| form.near) else {
                return Ok(None);
            };
            let Some(toe) = form.place(k, foot, None)? else {
                return Ok(None);
            };
            let Some(root) = form.place(k, s.root, Some(toe))? else {
                return Ok(None);
            };
            let on = [form.unwrapped(root, toe), toe].map(|p| [p.x, p.y].map(Ivl::from));
            let Some((found, _)) =
                form.section_turns(&leader, [s.t; 2], on, across, [leg, reach])?
            else {
                return Ok(None);
            };
            *turn = found;
        }
        Ok(Some(turns))
    }

    /// Sets how far each support's section turns round its foot over each of the proved
    /// `pieces` of a span ([`BoundPiece::turns`]; the enclosure of
    /// [`FootBlend::station_turns`] with the leader's parameter over the piece), and proves
    /// that no other part of a support comes into the corner between the feet
    /// ([`FootBlend::sheets_clear`]). A plane is skipped: its section is its tangent. A support
    /// whose form is not near it ([`ProofSupport`]) is not proved. The
    /// first support on which either is not proved, or `None`.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn turn_pieces(
        &self,
        k: &Kernel,
        forms: [&ProofSupport; 2],
        leader: &crate::blend::fillet_section::certificate::NurbsCurve,
        legs: [f64; 2],
        pieces: &mut [BoundPiece],
    ) -> Result<Option<usize>> {
        use crate::blend::fillet_section::certificate::curve_derivs_over_about;
        let [leg1, leg2] = legs;
        let reach = leg1.max(leg2);
        if let Some(i) = forms.iter().position(|form| !form.near) {
            return Ok(Some(i));
        }
        pieces.sort_by(|a, b| a.from.total_cmp(&b.from));
        let mut rounds: [Vec<SectionRound>; 2] = [Vec::new(), Vec::new()];
        for piece in pieces.iter_mut() {
            k.check_cancelled(OP)?;
            let (lo, hi) = (piece.from, piece.to);
            let tm = 0.5 * (lo + hi);
            let dt = Ivl::new(lo, hi) - Ivl::from(tm);
            let Some(about) = joint_point(leader, tm)? else {
                return Ok(Some(0));
            };
            let over = curve_derivs_over_about(leader, Ivl::new(lo, hi), 0, None, about)?;
            let Some(&e) = over.first() else {
                return Ok(Some(0));
            };
            // each toe over the piece: its place on the form, and from the root
            let toes = piece.paths.map(|p| {
                let ([m0, m1], [s0, s1]) = (p.mid.map(Ivl::from), p.slope.map(Ivl::from));
                let [d0, d1] = p.held;
                [m0 + s0 * dt + d0, m1 + s1 * dt + d1]
            });
            let mut legs_over = Vec::with_capacity(2);
            for (i, (form, toe)) in forms.iter().zip(toes).enumerate() {
                let Some(p) = form.partials_shifted(toe, 0, Some(about))? else {
                    return Ok(Some(i));
                };
                legs_over.push(isub(p.at(0, 0), e));
            }
            let &[w1, w2] = legs_over.as_slice() else {
                return Ok(Some(0));
            };
            // a direction both toes lie ahead in: so does all of the corner between them
            let (f1, f2) = (ivl_mid(w1).0, ivl_mid(w2).0);
            let ahead = f1 * (1.0 / leg1) + f2 * (1.0 / leg2);
            let behind = [w1, w2].iter().position(|w| {
                let is_ahead = idot(*w, fixed(ahead)).lo > 0.0;
                !is_ahead
            });
            if behind.is_some() {
                return Ok(behind);
            }
            let ends = [self.root_at(k, lo)?.0, self.root_at(k, hi)?.0];
            let across = [(f2 - f1, leg1), (f1 - f2, leg2)];
            for (i, (((form, toe), (across, leg)), (turn, round))) in forms
                .into_iter()
                .zip(toes)
                .zip(across)
                .zip(piece.turns.iter_mut().zip(&mut rounds))
                .enumerate()
            {
                if self.is_plane(i) {
                    continue;
                }
                let Some([r0, r1]) = Self::root_box(k, form, leader, ends, [lo, hi])? else {
                    return Ok(Some(i));
                };
                // on the toe's side of a seam
                let [t0, t1] = toe;
                let at = Point2::new(r0.mid(), r1.mid());
                let on = form.unwrapped(at, Point2::new(t0.mid(), t1.mid()));
                let root = [r0 + Ivl::from(on.x - at.x), r1 + Ivl::from(on.y - at.y)];
                let Some((found, held)) =
                    form.section_turns(leader, [lo, hi], [root, toe], across, [leg, reach])?
                else {
                    return Ok(Some(i));
                };
                *turn = found;
                round.push(SectionRound { held, ahead });
            }
        }
        for (i, (form, round)) in forms.into_iter().zip(&rounds).enumerate() {
            if !self.is_plane(i) && !Self::sheets_clear(k, form, leader, pieces, round, reach)? {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    /// Whether `support`, outside the boxes `rounds` its section was read in, has no point in
    /// the corner between the two feet no farther from the root than `reach`, at any
    /// parameter of `pieces` (in order along the leader): where an arc could meet a part of
    /// the support that folds back over the bead, which its section round the foot does not
    /// show. The form's whole domain is cut into cells, each enclosed against the root and the
    /// tangent over a run of pieces, and set aside where it misses the station's plane, lies
    /// farther than `reach` (and the fit tolerance) from the root, or, over one piece, lies
    /// behind the root ([`SectionRound::ahead`]) or in that piece's own box. A cell is cut in
    /// two, down to [`SHEET_SMALLEST`] of the box and at most [`SHEET_CELLS`] cells a piece. Over
    /// a run, one no larger than the root's own travel, in the first piece's box or cut down
    /// that far goes to the run's two halves: only one piece alone sets aside what lies round
    /// its root, and a joint traced between two faces can start in pieces far shorter than the
    /// smallest cell. `false` where a cell is left over one piece: not proved, which is no claim
    /// that the support is there. It takes the whole form, not the face on it, so a build and
    /// its rebuild, which has no face, agree.
    ///
    /// # Errors
    ///
    /// Those of the enclosures; a cancel.
    fn sheets_clear(
        k: &Kernel,
        support: &ProofSupport,
        leader: &crate::blend::fillet_section::certificate::NurbsCurve,
        pieces: &[BoundPiece],
        rounds: &[SectionRound],
        reach: f64,
    ) -> Result<bool> {
        use crate::blend::fillet_section::certificate::curve_derivs_over_about;
        use crate::blend::fillet_section::interval::round_up;
        use crate::blend::fillet_section::series::V3;
        let (lo, hi) = (support.domain.min(), support.domain.max());
        let finite = [lo.x, lo.y, hi.x, hi.y].iter().all(|x| x.is_finite());
        if !finite || pieces.len() != rounds.len() {
            return Ok(false);
        }
        let far = reach + WELD_FIT_TOLERANCE;
        let far2 = Ivl::from(far) * Ivl::from(far);
        let [pu, pv] = support.period;
        let mut budget = SHEET_CELLS.saturating_mul(pieces.len());
        // a run of pieces, from and to (not in it), and the cells not yet set aside over it
        let whole = [Ivl::new(lo.x, hi.x), Ivl::new(lo.y, hi.y)];
        let mut work: Vec<(usize, usize, Vec<[Ivl; 2]>)> = vec![(0, pieces.len(), vec![whole])];
        while let Some((from, to, mut cells)) = work.pop() {
            let run = pieces.get(from..to).unwrap_or_default();
            let (Some(first), Some(last), Some(round)) =
                (run.first(), run.last(), rounds.get(from))
            else {
                return Ok(false);
            };
            let single = run.len() == 1;
            let ts = Ivl::new(first.from, last.to);
            let tm = ts.mid();
            let Some(about) = joint_point(leader, tm)? else {
                return Ok(false);
            };
            let at_mid = curve_derivs_over_about(leader, Ivl::from(tm), 0, None, about)?;
            let over = curve_derivs_over_about(leader, ts, 2, None, about)?;
            let (Some(&em), Some(&e), Some(&e1), Some(&e2)) =
                (at_mid.first(), over.first(), over.get(1), over.get(2))
            else {
                return Ok(false);
            };
            let dt = ts - Ivl::from(tm);
            let half = Ivl::from(dt.mag());
            let smooth = !leader.u.iter().any(|&u| ts.lo < u && u < ts.hi);
            let ahead = fixed(round.ahead);
            let drift = idot(e1, ahead) * dt;
            let size = |v: V3<Ivl>| {
                [v.x, v.y, v.z]
                    .iter()
                    .fold(0.0, |m: f64, c| m.max(c.hi - c.lo))
            };
            let travel = size(e);
            let [hu, hv] = round.held;
            // whether a cell lies in the piece's box, in the period nearest it
            let inside = |x: Ivl, h: Ivl, period: Option<f64>| {
                let by = period.map_or(0.0, |p| p * ((h.mid() - x.mid()) / p).round());
                x.lo + by >= h.lo && x.hi + by <= h.hi
            };
            let mut left = Vec::new();
            while let Some([u, v]) = cells.pop() {
                k.check_cancelled(OP)?;
                if inside(u, hu, pu) && inside(v, hv, pv) {
                    if !single {
                        left.push([u, v]);
                    }
                    continue;
                }
                let Some(rest) = budget.checked_sub(1) else {
                    return Ok(false);
                };
                budget = rest;
                // `None`: a cell across a whole period or not enclosed, cut further
                if let Some(p) = support.partials_shifted([u, v], 0, Some(about))? {
                    let p = p.at(0, 0);
                    let w = isub(p, e);
                    let off = idot(w, e1);
                    if off.lo > 0.0 || off.hi < 0.0 || ivl_gap(w, Point3::ZERO) > far {
                        continue;
                    }
                    let from_mid = isub(p, em);
                    if single {
                        // where `w·e′ = 0`, `|S − e|²` is stationary in `t`, so it is below its
                        // value at the piece's middle by its bend alone, `(|e′|² − w·e″) dt²`
                        let bend = (idot(e1, e1) - idot(w, e2)).hi.max(0.0);
                        let near = Ivl::from(ivl_gap(from_mid, Point3::ZERO));
                        let least = near * near - Ivl::from(round_up(bend)) * half * half;
                        if smooth && least.lo > far2.hi {
                            continue;
                        }
                        if (idot(from_mid, ahead) - drift).hi < 0.0 {
                            continue;
                        }
                    } else if size(p) <= travel {
                        left.push([u, v]);
                        continue;
                    }
                }
                let share = |x: Ivl, h: Ivl| (x.hi - x.lo) / (h.hi - h.lo);
                let (su, sv) = (share(u, hu), share(v, hv));
                let large = su.max(sv) > SHEET_SMALLEST;
                if !large {
                    if single {
                        return Ok(false);
                    }
                    left.push([u, v]);
                    continue;
                }
                if su >= sv {
                    let m = u.mid();
                    cells.push([Ivl::new(u.lo, m), v]);
                    cells.push([Ivl::new(m, u.hi), v]);
                } else {
                    let m = v.mid();
                    cells.push([u, Ivl::new(v.lo, m)]);
                    cells.push([u, Ivl::new(m, v.hi)]);
                }
            }
            if !left.is_empty() {
                let m = usize::midpoint(from, to);
                work.push((from, m, left.clone()));
                work.push((m, to, left));
            }
        }
        Ok(true)
    }

    /// Whether an arc at the station `s` is clear of support `i`, a cylinder, where the other
    /// support is a plane square to its axis (a bulkhead fitted square in a bent channel, B3
    /// SM33); `None` where it is not that case, for [`FootBlend::arc_unproved`] to read as
    /// before. The joint is then a circle square to the axis, so every station plane holds the
    /// axis and cuts the cylinder in two rulings. The one through the foot (and the root, on
    /// the same side of the axis) is the section's tangent there, read as a plane's: the other
    /// foot strictly on the side the other face leaves the root on. The other ruling, the far
    /// wall 2R across, lies beyond the chord: an arc of at most half a circle (the overhang and
    /// concave bounds are under `c / 2`) stays within its chord of the foot, so a chord under
    /// 2R keeps it short of that wall.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn ruling_clear(
        &self,
        k: &Kernel,
        s: &FootStation,
        i: usize,
        cone: &crate::surface::cone::Cone,
    ) -> Result<Option<bool>> {
        use crate::surface::surface::p2::SurfaceKind;
        let (Some(side), Some(across)) = (self.sides.get(i), self.sides.get(1 - i)) else {
            return Ok(None);
        };
        if !matches!(across.surface.geometry().kind(), SurfaceKind::Plane(_)) {
            return Ok(None);
        }
        let (Some(&uv), Some(&across_uv), Some(&foot), Some(&other)) = (
            s.uv.get(i),
            s.root_uv.get(1 - i),
            s.feet.get(i),
            s.feet.get(1 - i),
        ) else {
            return Ok(None);
        };
        let Some(m) = normal_at(k, &across.surface, across_uv)? else {
            return Ok(None);
        };
        let axis = cone.rev.position.z_axis();
        if m.cross(axis).length() > SQUARE_TO_AXIS {
            return Ok(None);
        }
        let Some(n) = normal_at(k, &side.surface, uv)? else {
            return Ok(Some(false));
        };
        let o = cone.rev.position.origin();
        let radial = |p: Point3| {
            let off = p - o;
            off - axis * off.dot(axis)
        };
        let (at_foot, at_root) = (radial(foot), radial(s.root));
        // the foot on the root's ruling, not the far wall's
        let same_ruling = at_foot.dot(at_root) > 0.0;
        // the foot's ruling: the other foot strictly on the bead's side of it (a NaN is not)
        let rise = n.dot(m.cross(s.tangent) * across.side);
        let off_ruling = rise * n.dot(other - foot) > 0.0;
        // the far wall: the chord under the bore's width
        let short = foot.distance(other) < 2.0 * at_foot.length() * (1.0 - 1e-9);
        Ok(Some(same_ruling && off_ruling && short))
    }
}

/// How far a plane's normal may lean off a cylinder's axis and still be read as square to it
/// ([`FootBlend::ruling_clear`]: the length of their cross product, unit vectors).
const SQUARE_TO_AXIS: f64 = 1e-9;

impl FootBlend {
    /// Checks `within`, the spans' leader parameters (none: the whole interval): each a number,
    /// from before to, inside the interval, after the one before it (spans that meet are kept).
    /// Asked before any answer, so a span the build could not use is refused whatever the faces
    /// hold (`CodeRabbit` on #29090).
    ///
    /// # Errors
    ///
    /// Native invalid input for a span that is not so.
    fn check_within(&self, within: &[[f64; 2]]) -> Result<()> {
        let (lo, hi) = (self.interval.min(), self.interval.max());
        let mut last = lo;
        for &[from, to] in within {
            if !(from.is_finite() && to.is_finite() && last <= from && from < to && to <= hi) {
                return Err(SolidError::invalid_input(
                    OP,
                    "a weld's spans are numbers in order along the joint, inside it, none overlapping the next",
                ));
            }
            last = to;
        }
        Ok(())
    }

    /// The stations a weld's sizes are checked and searched at: on the leader's knots in the
    /// interval, at least 4 between each two and 32 in all. `within` the spans' leader
    /// parameters, ascending (none: the whole interval): only the stations inside them, and
    /// their ends, as the bead covers no more.
    ///
    /// # Errors
    ///
    /// Those of the knots.
    fn check_stations(&self, within: &[[f64; 2]]) -> Result<Vec<f64>> {
        let breaks = self.breaks()?;
        // at least 32 stations, and 4 between each two knots
        let per = 32_usize
            .div_ceil(breaks.len().saturating_sub(1).max(1))
            .max(4);
        let mut ts = Vec::new();
        for pair in breaks.windows(2) {
            let &[lo, hi] = pair else { continue };
            ts.extend((0..per).map(|i| lo + (hi - lo) * i as f64 / per as f64));
        }
        ts.extend(breaks.last().copied());
        if !within.is_empty() {
            ts.extend(within.iter().flatten().copied());
            ts.retain(|t| within.iter().any(|&[a, b]| (a..=b).contains(t)));
            ts.sort_by(f64::total_cmp);
            ts.dedup();
        }
        Ok(ts)
    }

    /// Where the span `span` of the leader is cut into the segments it is built in
    /// ([`FootBlend::add_span`]), ends included, and whether it is the whole of a closed
    /// joint: that is built in four (`CLOSED_SEGMENTS`) segments, each face less than a
    /// turn; any other span is one segment.
    fn cuts(&self, span: [f64; 2]) -> (Vec<f64>, bool) {
        let [lo, hi] = span;
        let (a, b) = (self.interval.min(), self.interval.max());
        let gap = 1e-12 * (1.0 + a.abs().max(b.abs()));
        let whole = (lo - a).abs() <= gap && (hi - b).abs() <= gap;
        let ring = self.closed && whole;
        let pieces = if ring { CLOSED_SEGMENTS } else { 1 };
        let cuts = (0..=pieces)
            .map(|i| lo + (hi - lo) * i as f64 / pieces as f64)
            .collect();
        (cuts, ring)
    }

    /// Whether the spans `spans` of a weld (leader parameters, in order) meet across the seam
    /// of a closed joint: the first starts at the joint's start and the last ends at its end,
    /// which is the same station. Those two are then one piece of the bead, with no end caps
    /// there ([`FootBlend::add_span_capped`]); apart, each would end in its own cap on the
    /// same section, as two spans that meet end to start inside the joint would
    /// ([`crate::surface::procedural_blend::bead::BeadSpan::along`] makes those one span).
    /// One span that is the whole joint is a ring, built in four segments, not this.
    #[must_use]
    pub fn meets_across_seam(&self, spans: &[[f64; 2]]) -> bool {
        let (a, b) = (self.interval.min(), self.interval.max());
        let gap = 1e-12 * (1.0 + a.abs().max(b.abs()));
        match (spans.first(), spans.last()) {
            (Some(&[from, _]), Some(&[_, to])) => {
                self.closed && spans.len() > 1 && (from - a).abs() <= gap && (to - b).abs() <= gap
            }
            _ => false,
        }
    }

    /// The segments a weld over `within` is built in (the weld's spans as leader parameters;
    /// none: the whole interval), in order: each span's own ([`FootBlend::cuts`]). The feet
    /// are proved segment by segment ([`FootBlend::prove_feet`]), by the build, by a size's
    /// search and by a record's rebuild alike.
    fn segments_of(&self, within: &[[f64; 2]]) -> Vec<[f64; 2]> {
        // shortcut: a size's search does not know a weld's shaped ends: it proves the feet at
        // the whole legs over each span, not under an end's leg law over its zone
        // ([`FootBlend::span_segments`]), so the size it names is proved for the bead with
        // square ends; search under the law when a shaped bead's retry at a size named is
        // refused
        let whole = [[self.interval.min(), self.interval.max()]];
        let spans: &[[f64; 2]] = if within.is_empty() { &whole } else { within };
        let mut segments = Vec::new();
        for &span in spans {
            let (cuts, _) = self.cuts(span);
            segments.extend(cuts.iter().zip(cuts.iter().skip(1)).map(|(&a, &b)| [a, b]));
        }
        segments
    }

    /// `refused`, a refusal of this joint's bead with the legs `legs` and the face `face` (one
    /// arc at a sagitta, or two halves), with its size searched over the whole weld: the piece
    /// that failed (one
    /// segment of a closed joint, one span of a stitch) names the size that builds over
    /// itself, and another piece may take a smaller one. For no toe at the leg, a leg on that
    /// side, up to the size named, at which that side's feet are proved over every segment of
    /// `within` (the weld's spans as leader parameters; none: the whole interval), the
    /// segments the build proves them on (`FootBlend::leg_fit`); where none is, the refusal
    /// names no size. For an arc (or a half) that cuts into a face, the sagitta that fits over
    /// all the spans ([`FootBlend::sagitta_that_fits`] of the part the fit names, proved),
    /// where it is below the size named. A
    /// toe off its face is searched over [`FootBlend::check_stations`] as it is
    /// ([`FootBlend::toes_on_faces`]). A leg's size is its own side's: that side's feet are
    /// proved at it and the other side is not looked at, so the other side's refusal comes
    /// once this one's size is asked. Any other error is returned as it is.
    ///
    /// # Errors
    ///
    /// Those of the evaluations of the search.
    pub fn fit_over(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
        within: &[[f64; 2]],
        refused: SolidError,
    ) -> Result<SolidError> {
        crate::profile::profile_scope!(k, "weld::foot::fit_over");
        use crate::error::blend::NoRoomReason;
        let face = face.into();
        let no_toe = matches!(
            refused.blend_failure(),
            Some(BlendFailure::NoRoom(NoRoomReason::NoToeAtLeg))
        );
        let mut failure = match refused {
            SolidError::Failed(failure) => failure,
            other => return Ok(other),
        };
        // where no size builds, the search runs as for a size of 0, below which it finds none;
        // an error of its evaluations is returned as for any size
        let fit = match (failure.fit, failure.none_builds) {
            (Some(fit), _) => fit,
            (None, Some(measure)) => Fit::closed(0.0, measure, Bound::AtMost, None),
            (None, None) => return Ok(SolidError::Failed(failure)),
        };
        let size = match fit.measure {
            FitMeasure::Leg if no_toe => {
                let face = failure.site.face;
                let side = self.sides.iter().position(|s| {
                    face.is_some() && s.face.map(crate::error::TargetFace::of_target) == face
                });
                match side {
                    Some(i) if fit.size > 0.0 => {
                        let mut upto = legs;
                        if let Some(own) = upto.get_mut(i) {
                            *own = fit.size;
                        }
                        let segments = self.segments_of(within);
                        let Some(proved) = self.leg_fit(k, i, &segments, None, upto)? else {
                            failure.fit = None;
                            return Ok(SolidError::Failed(failure));
                        };
                        proved
                    }
                    _ => fit.size,
                }
            }
            // (one span's size is the weld's already)
            measure @ (FitMeasure::Sagitta
            | FitMeasure::SagittaFirstHalf
            | FitMeasure::SagittaSecondHalf)
                if within.len() > 1 =>
            {
                fit.size
                    .min(self.sagitta_that_fits(k, legs, face, measure, within)?)
            }
            _ => fit.size,
        };
        // the same fit at the size found: its bound and whether it is met hold for it too
        let mut fit = fit;
        fit.size = size;
        failure.set_fit(fit);
        Ok(SolidError::Failed(failure))
    }

    /// The largest sagitta (a magnitude, on its side) the part of the face `face` that
    /// `measure` names (the arc's for [`FitMeasure::Sagitta`], a half's for
    /// [`FitMeasure::SagittaFirstHalf`] and [`FitMeasure::SagittaSecondHalf`]) takes on this
    /// joint's bead with the
    /// legs `legs` over `within` (the weld's spans as leader parameters; none: the whole
    /// interval): the least of the spans' own sizes ([`FootBlend::sagitta_bound`], each span
    /// enclosed alone), which are the sizes the build reads span by span
    /// ([`FootBlend::add_span`]), so a bead at this sagitta is not refused for its sagitta. It
    /// is named only once the feet are proved over `within` ([`FootBlend::prove_within`]),
    /// by the proof the build runs on the same segments: a size it could not build is not a
    /// fit.
    ///
    /// # Errors
    ///
    /// Native invalid input for a `measure` that names no part of `face`;
    /// [`crate::error::blend::WeldGap::ConcaveNotProved`] for a concave arc on a support where
    /// the bound is not proved ([`FootBlend::station_turns`] where the angle at the foot is
    /// not enough); the refusal of a station of `within` that is not made at the legs; those of
    /// [`FootBlend::prove_feet`]; [`BlendFailure::NotCertified`] where the feet are proved
    /// and the bound is still not enclosed above 0; those of the evaluations.
    pub fn sagitta_that_fits(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
        measure: FitMeasure,
        within: &[[f64; 2]],
    ) -> Result<f64> {
        crate::profile::profile_scope!(k, "weld::foot::sagitta_that_fits");
        let Some(part) = FacePart::of(face.into())
            .into_iter()
            .find(|p| p.measure() == measure)
        else {
            return Err(SolidError::invalid_input(
                OP,
                "a sagitta's fit names a part of the bead's face",
            ));
        };
        let whole = [[self.interval.min(), self.interval.max()]];
        let spans: &[[f64; 2]] = if within.is_empty() { &whole } else { within };
        let mut fit = f64::INFINITY;
        for &span in spans {
            fit = fit.min(self.sagitta_bound(k, legs, part, span)?.0);
        }
        self.prove_within(k, legs, within)?;
        Ok(fit)
    }

    /// The sagitta of the face's part `part` (the arc, or a half) that fits over the span
    /// `span` (a magnitude) and the leader's parameter
    /// the least bound is near; the feet's chains are not proved here
    /// ([`FootBlend::sagitta_that_fits`] proves them before it names the size).
    ///
    /// On a straight edge between two planes the bound is the same at every parameter, the
    /// planar bead's closed form ([`BeadDefinition::bound`], at the wedge its frame reads):
    /// the size is the float below it, the planar bead's own fit, so the bead takes every
    /// sagitta the planar bead takes and no other. That closed form is evaluated in floats,
    /// not enclosed: it is within rounding of the bound, and can take a sagitta a few last
    /// places past it, as the planar bead does. The wedge is the one read from the edge
    /// ([`FootBlend::of_edge`]): the blend's edge, leader, interval and supports are not
    /// changed after it, so it is used as it is. On any other joint it is the float below
    /// the lower end [`FootBlend::bound_over`] encloses over the span (the bound is open, and
    /// every sagitta below that lower end is below the bound at every parameter); a lower end
    /// not above 0 proves no size and is not named. A half's closed form between two planes is
    /// [`half_bound`] at the planar bead's toes (the line to the root is the face there).
    ///
    /// [`BeadDefinition::bound`]: crate::surface::procedural_blend::bead::BeadDefinition::bound
    ///
    /// # Errors
    ///
    /// As [`FootBlend::sagitta_that_fits`].
    fn sagitta_bound(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        part: FacePart,
        span: [f64; 2],
    ) -> Result<(f64, f64)> {
        use crate::blend::fillet_section::interval::round_down;
        use crate::surface::procedural_blend::bead::BeadDefinition;
        use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
        let within = core::slice::from_ref(&span);
        let planar = self
            .planar
            .and_then(|wedge| ChamferDefinition::new(ChamferSize::Distances(legs), wedge).ok());
        if let Some(chamfer) = planar {
            let sagitta = part.sagitta;
            let bound = match part.half {
                None => BeadDefinition { chamfer, sagitta }.bound(sagitta),
                Some(i) => planar_half_bound(&chamfer, i, sagitta),
            };
            // the float below the open bound, as `BeadDefinition::new` names it
            let fit = if bound > 0.0 {
                f64::from_bits(bound.to_bits() - 1)
            } else {
                0.0
            };
            let [from, to] = span;
            return Ok((fit, 0.5 * (from + to)));
        }
        let enclosed = self.part_bound_over(k, legs, part, span)?;
        if let Some((lower, at)) = enclosed.ok().filter(|&(lower, _)| lower > 0.0) {
            return Ok((round_down(lower).max(0.0), at));
        }
        // why: a station's or the feet's proof's own refusal, where they have one
        let stations = self.prove_within(k, legs, within)?;
        Err(SolidError::blend(
            OP,
            BlendFailure::NotCertified {
                halvings: BOUND_HALVINGS,
                stations,
            },
        ))
    }

    /// Proves the feet at the legs `legs` over `within` (the weld's spans as leader
    /// parameters; none: the whole interval), segment by segment as the build proves them
    /// ([`FootBlend::segments_of`], [`FootBlend::prove_feet`]): the stations the proofs made.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::prove_feet`].
    pub fn prove_within(&self, k: &Kernel, legs: [f64; 2], within: &[[f64; 2]]) -> Result<usize> {
        let mut made = 0;
        for segment in self.segments_of(within) {
            made += self.prove_feet(k, legs, segment)?.stations;
        }
        Ok(made)
    }

    /// The open bound on `|sagitta|` at the leader's parameter `t` with the legs `legs`
    /// ([`FootBlend::station_bound`]); `None` where the station is not made.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::station_bound`].
    pub fn bound_at(
        &self,
        k: &Kernel,
        t: f64,
        legs: [f64; 2],
        sagitta: f64,
    ) -> Result<Option<f64>> {
        Ok(match self.try_station(k, t, legs, None)? {
            Ok(s) => Some(self.station_bound(k, &s, FacePart::arc(sagitta))?),
            Err(_) => None,
        })
    }

    /// Refuses a concave arc on a support where its bound is not proved
    /// ([`FootBlend::arc_unproved`]), at [`FootBlend::check_stations`] of `within`
    /// (stations not made are skipped: their own refusal comes with the build).
    ///
    /// # Errors
    ///
    /// [`crate::error::blend::WeldGap::ConcaveNotProved`]; those of the evaluations.
    pub fn concave_gate(&self, k: &Kernel, legs: [f64; 2], within: &[[f64; 2]]) -> Result<()> {
        let ts = self.check_stations(within)?;
        self.sagitta_fit(k, &ts, legs, -1.0)?;
        Ok(())
    }

    /// Refuses a convex arc on a support where its bound is not proved
    /// ([`FootBlend::arc_unproved`]), at [`FootBlend::check_stations`] of `within` (stations
    /// not made are skipped: their own refusal comes with the build). Nothing is refused on
    /// a straight edge between two planes, where the bead is the planar bead's.
    ///
    /// # Errors
    ///
    /// [`crate::error::blend::WeldGap::ConvexNotProved`]; those of the evaluations.
    pub fn convex_gate(&self, k: &Kernel, legs: [f64; 2], within: &[[f64; 2]]) -> Result<()> {
        if self.planar.is_some() {
            return Ok(());
        }
        let ts = self.check_stations(within)?;
        self.sagitta_fit(k, &ts, legs, 1.0)?;
        Ok(())
    }

    /// A lower end of the bound on `|sagitta|` ([`FootBlend::station_bound`], on `sagitta`'s
    /// side) over every parameter of the span `span` (leader parameters), with the legs
    /// `legs`: enclosed, not sampled, and within [`BOUND_SHARE`] of the least bound over it
    /// where [`least_bound`] knows the bound at some parameter and none of its limits runs
    /// out (further below otherwise, and still a lower end). One span at a time: the build
    /// reads each span's lower end alone and the fit is the least of them
    /// ([`FootBlend::sagitta_bound`]), and a run over several spans would share
    /// [`least_bound`]'s limits between them and could end elsewhere. Each stretch between two of
    /// [`FootBlend::check_stations`] is cut into pieces as [`FootBlend::prove_side`] cuts it
    /// and each foot proved over a piece ([`FootBlend::prove_piece`]: a piece not proved is
    /// halved, [`PROOF_HALVINGS`] times at most). Over a piece, and over its parts where the
    /// least bound is near ([`least_bound`]), the leader, each foot and its support's normal
    /// are Taylor models in the leader's parameter ([`foot_on_cell`]; the fillet's feet take
    /// the same models, [`crate::blend::fillet_section::feet_tm`]), and each foot's bound, `(c
    /// / 2) tan(beta / 2)` concave or the overhang bound `(c / 2) tan((pi / 2 - beta) / 2)`
    /// convex (on a straight edge between two planes the planar bead's, `(c / 2) tan((pi -
    /// beta) / 2)`; [`FootBlend::arc_bound`]), is composed from them ([`toe_bound_over`]).
    /// The normals are those of the supports' forms, the surfaces the feet are proved on.
    /// For an arc that is gated (every one but the planar bead's convex arc) the other foot
    /// is enclosed off each support's tangent plane at the foot over every part too, so what
    /// [`FootBlend::arc_unproved`] reads at the check stations holds between them. Where that
    /// is not enough at some check station, `beta` is moved by how far the sections turn over
    /// each piece ([`FootBlend::turn_pieces`]).
    ///
    /// With the lower end, the middle of the part of the leader it was found on. `Err` with
    /// the reason where no bound is proved: a station is not made, a support has no form, a
    /// piece stays unproved or a part unenclosed after the halvings.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::station_bound`] (an arc on a support where the bound at its
    /// feet is not proved enough) and of the enclosures.
    pub fn bound_over(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        sagitta: f64,
        span: [f64; 2],
    ) -> Result<std::result::Result<(f64, f64), &'static str>> {
        self.part_bound_over(k, legs, FacePart::arc(sagitta), span)
    }

    /// [`FootBlend::bound_over`] for the face's part `part`: the arc, or a half, whose bound
    /// ([`FootBlend::station_bound`]) [`least_bound`] encloses in the same way ([`BoundLaw`]).
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::bound_over`].
    fn part_bound_over(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        part: FacePart,
        span: [f64; 2],
    ) -> Result<std::result::Result<(f64, f64), &'static str>> {
        use crate::blend::fillet_section::certificate::NurbsCurve;
        check_legs(legs)?;
        let leader = NurbsCurve::of(&self.leader)?;
        let [one, two] = &self.sides;
        let (Some(first), Some(second)) = (
            ProofSupport::of(k, &one.surface)?,
            ProofSupport::of(k, &two.surface)?,
        ) else {
            return Ok(Err("a support has no form to prove its foot on"));
        };
        let [leg1, leg2] = legs;
        let reach = leg1.min(leg2) * PIECE_OF_LEG;
        let mut pieces = Vec::new();
        let mut near: Option<FootStation> = None;
        // the first support on which the bound at the feet is not proved alone
        let mut turned: Option<usize> = None;
        for t in self.check_stations(core::slice::from_ref(&span))? {
            let Ok(s) = self.try_station(k, t, legs, near.as_ref())? else {
                return Ok(Err(
                    "a check station of the joint is not made at these legs",
                ));
            };
            // the refusal of an arc on a support where the bound is not proved
            self.station_bound(k, &s, part)?;
            if turned.is_none() && self.arc_bound(part.sagitta) != ArcBound::Lean {
                turned = self.arc_unproved(k, &s)?;
            }
            let Some(before) = near.replace(s) else {
                continue;
            };
            // the span's pieces, each and its halves from a work list
            let cuts = (before.root.distance(s.root) / reach).ceil().max(1.0) as usize;
            let count = cuts.min(MAX_PIECES as usize);
            let mut work: Vec<(FootStation, FootStation, usize)> = Vec::new();
            let mut from = before;
            for j in 1..=count {
                let to = if j == count {
                    s
                } else {
                    let at = before.t + (s.t - before.t) * j as f64 / count as f64;
                    let Ok(made) = self.try_station(k, at, legs, Some(&from))? else {
                        return Ok(Err(
                            "a station between two check stations is not made at these legs",
                        ));
                    };
                    made
                };
                work.push((from, to, 0));
                from = to;
            }
            while let Some((a, b, depth)) = work.pop() {
                let ([fa1, fa2], [fb1, fb2]) = (a.feet, b.feet);
                let mut paths = Vec::new();
                for (form, leg, fa, fb) in [(&first, leg1, fa1, fb1), (&second, leg2, fa2, fb2)] {
                    let Some((.., path)) = Self::prove_piece(
                        k,
                        form,
                        &leader,
                        a.t,
                        b.t,
                        Ivl::from(leg),
                        fa,
                        fb,
                        &mut None,
                    )?
                    else {
                        break;
                    };
                    paths.push(path);
                }
                if let [path1, path2] = paths.as_slice() {
                    pieces.push(BoundPiece {
                        from: a.t.min(b.t),
                        to: a.t.max(b.t),
                        paths: [*path1, *path2],
                        turns: [[0.0; 2]; 2],
                    });
                    continue;
                }
                if depth >= PROOF_HALVINGS {
                    return Ok(Err("a foot is not proved over a piece of the joint"));
                }
                let Ok(mid) = self.try_station(k, 0.5 * (a.t + b.t), legs, Some(&a))? else {
                    return Ok(Err(
                        "the middle station of a halved piece is not made at these legs",
                    ));
                };
                work.push((mid, b, depth + 1));
                work.push((a, mid, depth + 1));
            }
        }
        let sides = [
            BoundSide {
                cn: &first.cn,
                period: first.period,
                leg: leg1,
            },
            BoundSide {
                cn: &second.cn,
                period: second.period,
                leg: leg2,
            },
        ];
        let law = BoundLaw {
            arc: self.arc_bound(part.sagitta),
            half: part.half,
        };
        let poll = || k.check_cancelled(OP);
        let (Some(i), Some(s)) = (turned, near) else {
            return least_bound(&pieces, &sides, &leader, law, &poll);
        };
        if let Some(i) = self.turn_pieces(k, [&first, &second], &leader, legs, &mut pieces)? {
            return Err(self.arc_gap(part, &s, i));
        }
        let bound = least_bound(&pieces, &sides, &leader, law, &poll)?;
        if bound.is_ok_and(|(lower, _)| lower > 0.0) {
            Ok(bound)
        } else {
            Err(self.arc_gap(part, &s, i))
        }
    }

    /// Checks that each toe lies on its face of `target` at the legs `legs`, with square ends:
    /// at [`FootBlend::check_stations`] of `within` (sampled), each foot's parameters
    /// classified on its face (trims included; `weld_bead`'s `face_holds`, on a copy of the
    /// part where the classification would make a trim curve in it). A toe off its face but on
    /// a face that continues its surface past a split (an imprint, a seam, a plate of two
    /// faces: [`continuing_faces`]) holds there. Stations not made are
    /// skipped (the build refuses them). `target` is left as it came in. Shaped ends:
    /// [`Self::toes_on_faces_except`].
    ///
    /// # Errors
    ///
    /// The refusal [`crate::error::blend::NoRoomReason::LegPastFace`] at the first
    /// toe found off its face, naming the face and the edge, with the largest leg on that side
    /// whose toes stay on the face at those stations (halved down from the leg until the bracket
    /// is `1e-7 (1 + hi)` wide, `hi` its upper end, less the face's tolerance, up to which a toe
    /// past the face's edge still holds; 0 where that leg is below the smallest the
    /// body builds, [`is_radius_supported`]: eight times its tolerance, as no leg on that side
    /// builds then; the other side is not looked at once one is off: its refusal comes once
    /// this size is asked); those of the classification.
    pub fn toes_on_faces(
        &self,
        k: &Kernel,
        target: &mut Brep,
        legs: [f64; 2],
        within: &[[f64; 2]],
    ) -> Result<()> {
        let square = [BeadEnd::Square; 2];
        self.toes_on_faces_except(k, target, legs, within, square, &|_| false)
            .map(drop)
    }

    /// Whether support `i`'s toe at the legs `legs` over the spans `within` is on its face of
    /// `target`, but for openings of it the bead is built over
    /// ([`FootBlend::toes_on_faces_except`]): the answer alone, no leg that fits searched.
    /// `target` is left as it came in.
    ///
    /// # Errors
    ///
    /// Those of the stations and of the classification.
    pub fn toe_over_openings(
        &self,
        k: &Kernel,
        target: &mut Brep,
        i: usize,
        legs: [f64; 2],
        within: &[[f64; 2]],
    ) -> Result<bool> {
        let (one, square) = (Toes::One(target), [BeadEnd::Square; 2]);
        let read = self.toes_held(k, one, legs, within, square, &|_| false, false, Some(i))?;
        Ok(read.is_some())
    }

    /// [`Self::toes_on_faces`] for a weld whose spans end as `ends` says, a toe for which
    /// `excused` holds counting as on its face: a bead's toe inside the block a neighbour's
    /// wall cuts from it afterwards at an inside corner, so just what the cut removes. The
    /// hook weakens the toe check, so it stays in the crate.
    ///
    /// A toe that runs off its face over an opening of it keeps its leg (#24180, 24 Dec 2026): a
    /// notch, long or short, or the face's end over a part of the weld. What decides is where the
    /// face's boundary crosses the strip and the toe's own line, not at which stations: the bead is
    /// refused only where the toe is off its face all along the weld or past an outer edge at a slant
    /// to it ([`FootBlend::over_openings`]), where the boundary found in
    /// the strip is not proved to fall away (a wall, a boss, a round the toe runs on to), or where
    /// the opening reaches the joint itself. The places come back ([`ToesRead`]). With shaped
    /// ends the strip and the toe's line are those of the ends' leg laws, and "all along" is all
    /// along the part that has the whole legs, and at the whole legs in the zones: in a zone the toe
    /// itself runs back to the joint in any case.
    ///
    /// In a shaped end's zone each station's toes are those of the zone's own legs there
    /// ([`FootBlend::toe_laws`]: the zones a flat bead of these legs takes, the shortest any
    /// sagitta gives, so no station's leg is below the bead's own and the check does not
    /// depend on the sagitta, which is read after the legs). A zone's station where a leg has
    /// fallen below the smallest the body builds ([`is_radius_supported`]) is passed over:
    /// its toe lies that close to the root, on the joint edge both faces share. A size named
    /// for a toe off its face is searched the same way: each leg tried on that side takes
    /// the zones of the legs it gives, so a retry at it passes this check.
    ///
    /// # Errors
    ///
    /// Those of [`Self::toes_on_faces`], the size named searched under the ends' leg laws.
    pub fn toes_on_faces_except(
        &self,
        k: &Kernel,
        target: &mut Brep,
        legs: [f64; 2],
        within: &[[f64; 2]],
        ends: [BeadEnd; 2],
        excused: &dyn Fn(Point3) -> bool,
    ) -> Result<ToesRead> {
        self.toes_held(
            k,
            Toes::One(target),
            legs,
            within,
            ends,
            excused,
            false,
            None,
        )
        .map(Option::unwrap_or_default)
    }

    /// Whether both toes at the legs `legs` lie on their faces of `target` at the leader's
    /// parameter `t`, with square ends: the station's feet from the root's direction alone
    /// ([`FootBlend::try_station`] with no station before it), each classified on its face as
    /// [`FootBlend::toes_on_faces`] classifies them (a foot past a periodic support's seam
    /// moved into the domain first; a toe off its face but on a face that continues its
    /// surface past a split holds there, [`FootBlend::onward`]). A station where a support
    /// gives no toe at its leg is off; one not made otherwise (a solve that does not converge
    /// from the root alone) holds, left to the build as [`FootBlend::toes_on_faces`] leaves
    /// it; a support with no face holds. `target` is left as it came in.
    ///
    /// (not upstream, #24180 W20: a fillet weld round a tube on a tube stops where its leg
    /// runs off its face, `solidcore_blend::blend::weld_bead::bead_stretches`.)
    ///
    /// # Errors
    ///
    /// Native invalid input for a leg that is not finite and positive; those of the station's
    /// evaluation and of the classification.
    pub fn toes_on_faces_at(
        &self,
        k: &Kernel,
        target: &mut Brep,
        legs: [f64; 2],
        t: f64,
    ) -> Result<bool> {
        self.toes_at(k, Toes::One(target), legs, t)
    }

    /// [`FootBlend::toes_on_faces_at`] with each support's face on its own body (support `i`'s
    /// face a face of `targets[i]`, as [`FootBlend::of_faces`] makes them), with the same rule
    /// for a station not made: no toe at the leg is off, any other miss holds. Each target is
    /// left as it came in; the caller passes standing copies
    /// ([`Brep::clone_standing_for_self`]), as [`FootBlend::toes_on_bodies`] classifies on.
    ///
    /// (not upstream, #24180 W20: a fillet weld round a branch tube on a main tube, two parts,
    /// stops where its leg runs off its face, `solidcore_blend::blend::weld_bead::joint_stretches`.)
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::toes_on_faces_at`].
    pub fn toes_on_bodies_at(
        &self,
        k: &Kernel,
        targets: [&mut Brep; 2],
        legs: [f64; 2],
        t: f64,
    ) -> Result<bool> {
        self.toes_at(k, Toes::Two(targets), legs, t)
    }

    /// [`FootBlend::toes_on_faces_at`] on `targets`, one body or two.
    fn toes_at(&self, k: &Kernel, mut targets: Toes<'_>, legs: [f64; 2], t: f64) -> Result<bool> {
        check_legs(legs)?;
        // no toe at the leg is off; a station not made otherwise (a solve that does not
        // converge from the root alone) is left to the build, as `toes_held` leaves it
        let s = match self.try_station(k, t, legs, None)? {
            Ok(s) => s,
            Err(Miss::Foot {
                kind: MissKind::NoToe,
                ..
            }) => return Ok(false),
            Err(_) => return Ok(true),
        };
        for (i, side) in self.sides.iter().enumerate() {
            let (Some(face), Some(&uv), Some(&foot), Some(target)) =
                (side.face, s.uv.get(i), s.feet.get(i), targets.get(i))
            else {
                continue;
            };
            let domain = side.surface.natural_uv_domain_with_nurb(k)?;
            let periods = periods_of(k, &side.surface, &domain)?;
            let uv = wrapped(&domain, periods, uv);
            if face_holds(k, target, face, uv)? {
                continue;
            }
            // a toe over a hole of the face is on it, as `toes_held` reads it (#24180 W19 item 2)
            let holes = hole_loops(k, target, face)?;
            if !holes.is_empty() && face_holds_except(k, target, face, uv, &holes)? {
                continue;
            }
            let onward = self.onward(k, target, face, legs)?;
            let onward = with_holes(k, target, &onward)?;
            if !held_on_any(k, target, &onward, foot)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// [`FootBlend::toes_on_faces`] with each support's face on its own body (support `i`'s
    /// face a face of `targets[i]`, as [`FootBlend::of_faces`] makes them: two bodies, or the
    /// same one twice), and the strip
    /// from the root to each toe **proved** on its face over the weld's spans `within` (none:
    /// the whole joint; `FootBlend::strip_off_face`), not only the toes at the stations: the
    /// face's own boundary does not cross it and one point of it is on the face. Both bodies
    /// are only read: the toes are classified on a standing copy of each
    /// ([`Brep::clone_standing_for_self`]).
    ///
    /// (not upstream, #15130: a bead between two separate bodies.)
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::toes_on_faces`], and a station with no toe refused as the build
    /// refuses it rather than skipped, with the largest leg whose toes and strip hold,
    /// searched down from the leg its feet are found at;
    /// [`crate::error::blend::WeldGap::StripNotProved`] where the strip's proof does not finish
    /// (at the point where it stopped); the strip's refusal the same as a toe's (at the
    /// point of the face's boundary found in it), each leg tried for the fit checked so too,
    /// the smallest leg a body builds being that of the body the toe is off. Where the proof
    /// does not finish at a leg the search for the fit tries (the face's boundary at about
    /// that leg's reach), that leg is taken as not holding and the search goes on below it,
    /// down to the strip's margin; with no leg proved to hold, the strip is refused as not
    /// proved. Where the faces
    /// are of two bodies the refusal names no face (a face id does not say whose): its point
    /// is the toe's, or the boundary's, on the support refused. Those of the copies.
    pub fn toes_on_bodies(
        &self,
        k: &Kernel,
        targets: [&Brep; 2],
        legs: [f64; 2],
        within: &[[f64; 2]],
    ) -> Result<()> {
        let square = [BeadEnd::Square; 2];
        self.toes_on_bodies_except(k, targets, legs, within, square, &|_| false)
            .map(drop)
    }

    /// [`FootBlend::toes_on_bodies`] under the shaped ends' leg laws `ends`, with the toes
    /// `excused` holds counting as on their faces, as [`FootBlend::toes_on_faces_except`] on
    /// one body: a bead between two bodies cut at a neighbour's wall at a corner
    /// (`beads_among` in the weld feature crate). The strips between the toes are proved as
    /// [`FootBlend::toes_on_bodies`] proves them, over the spans `within` under the ends' leg laws;
    /// `excused` does not narrow that proof, so it can refuse a bead whose cut stays clear of a
    /// face's gap (stricter than needed, never looser). An
    /// opening under a toe is built over and its places come back, as on one part
    /// ([`FootBlend::toes_on_faces_except`]), at a station or between two.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::toes_on_bodies`], the size named searched under the ends' leg
    /// laws.
    pub fn toes_on_bodies_except(
        &self,
        k: &Kernel,
        targets: [&Brep; 2],
        legs: [f64; 2],
        within: &[[f64; 2]],
        ends: [BeadEnd; 2],
        excused: &dyn Fn(Point3) -> bool,
    ) -> Result<ToesRead> {
        let [first, second] = targets;
        let mut first = first.clone_standing_for_self()?;
        let mut second = second.clone_standing_for_self()?;
        let targets = Toes::Two([&mut first, &mut second]);
        self.toes_held(k, targets, legs, within, ends, excused, true, None)
            .map(Option::unwrap_or_default)
    }

    /// Which toes' strips lie over a hole of their face (#24180 W19 item 2): for each support, the
    /// strip from the root to its toe at `legs` over the weld's spans `within` (none: the whole
    /// joint), proved against the rims of the [`hole_loops`] of its face and of the faces the toe
    /// runs on onto past a split of it ([`FootBlend::onward`]) only, as
    /// [`FootBlend::toes_on_bodies`] proves it against the rest. `true` where a hole's rim lies in
    /// it, or the proof does not finish (so the weld tells of a hole it may be built over). A hole
    /// that cuts the joint is a gap, not a hole under the toe, and is never reported: a joint
    /// stops at it only where the face holds a step beside the root ([`FootBlend::of_faces`]),
    /// where its rim meets the strip within the margin at the joint's end, which the proof
    /// clears. Each support's face on its own body, as [`FootBlend::of_faces`] makes them; both
    /// bodies are only read.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::toes_on_bodies`]' checks of the legs and spans; those of the copies,
    /// the topology and the proof.
    pub fn strips_over_holes(
        &self,
        k: &Kernel,
        targets: [&Brep; 2],
        legs: [f64; 2],
        within: &[[f64; 2]],
    ) -> Result<[bool; 2]> {
        let [first, second] = targets;
        let mut first = first.clone_standing_for_self()?;
        let mut second = second.clone_standing_for_self()?;
        self.over_holes(k, Toes::Two([&mut first, &mut second]), legs, within)
    }

    /// [`FootBlend::strips_over_holes`] with both supports' faces on one body, as
    /// [`FootBlend::of_edge`] makes them.
    ///
    /// # Errors
    ///
    /// As [`FootBlend::strips_over_holes`].
    pub fn strips_over_holes_on(
        &self,
        k: &Kernel,
        target: &Brep,
        legs: [f64; 2],
        within: &[[f64; 2]],
    ) -> Result<[bool; 2]> {
        let mut target = target.clone_standing_for_self()?;
        self.over_holes(k, Toes::One(&mut target), legs, within)
    }

    /// [`FootBlend::strips_over_holes`] on `targets`.
    fn over_holes(
        &self,
        k: &Kernel,
        mut targets: Toes<'_>,
        legs: [f64; 2],
        within: &[[f64; 2]],
    ) -> Result<[bool; 2]> {
        check_legs(legs)?;
        self.check_within(within)?;
        let mut over = [false; 2];
        for (i, slot) in over.iter_mut().enumerate() {
            let Some(target) = targets.get(i) else {
                continue;
            };
            if let Some(proved) = self.strip_at_holes(k, i, target, legs, within)? {
                *slot = !proved.held();
            }
        }
        Ok(over)
    }

    /// Side `i`'s strip at the legs `legs` over the spans `within`, read against the rims of the
    /// holes only ([`Rims::HolesOnly`]): those of its face of `target` and of the faces its toe runs
    /// on onto past a split of it ([`FootBlend::onward`]), as the build leaves them all out of its
    /// proof. `None` where there is no hole.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::faces_under`] and of the proof.
    fn strip_at_holes(
        &self,
        k: &Kernel,
        i: usize,
        target: &mut Brep,
        legs: [f64; 2],
        within: &[[f64; 2]],
    ) -> Result<Option<StripRead>> {
        let Some(face) = self.sides.get(i).and_then(|side| side.face) else {
            return Ok(None);
        };
        let faces = self.faces_under(k, target, face, legs)?;
        let asked: Vec<LoopId> = faces
            .iter()
            .flat_map(|(_, holes)| holes.iter().copied())
            .collect();
        if asked.is_empty() {
            return Ok(None);
        }
        let mut strip = self.strip_off_faces(
            k,
            i,
            target,
            face,
            faces.get(1..).unwrap_or_default(),
            StripLegs::whole(legs),
            within,
            &Rims::HolesOnly(asked),
        )?;
        strip.holes = true;
        Ok(Some(strip))
    }

    /// [`FootBlend::toes_on_faces`] on `targets`, under the shaped ends' leg laws `ends` with
    /// the toes `excused` holds counting as on their faces
    /// ([`FootBlend::toes_on_faces_except`]), and with the strips proved where `prove`
    /// ([`FootBlend::toes_on_bodies`]). Where `prove`, a station with no toe is refused as
    /// the build refuses it (`NoToeAtLeg`), with the leg that fits searched on the faces as
    /// for a toe off its face, from the leg its feet are found at ([`FootBlend::refusal`], on
    /// the supports' surfaces) down: the leg named is one whose toes and strip hold.
    ///
    /// Read on the planes whole ([`FootBlend::on_whole_planes`]): a toe past a plane's domain is
    /// off its face there, not missed. Each side is judged by
    /// [`FootBlend::opened`]. The leg that fits is the largest, halved down to, whose toe is on its
    /// face at some station and over openings elsewhere. `alone`: that side only, and `None` where
    /// it is refused, no leg searched.
    #[allow(clippy::too_many_arguments)]
    fn toes_held(
        &self,
        k: &Kernel,
        mut targets: Toes<'_>,
        legs: [f64; 2],
        within: &[[f64; 2]],
        ends: [BeadEnd; 2],
        excused: &dyn Fn(Point3) -> bool,
        prove: bool,
        alone: Option<usize>,
    ) -> Result<Option<ToesRead>> {
        crate::profile::profile_scope!(k, "weld::foot::toes_held");
        check_legs(legs)?;
        let ts = self.check_stations(within)?;
        let wide = self.on_whole_planes(legs)?;
        // in a zone, a leg below the bodies' resolution: its toe is at the root
        let resolution = (0..2)
            .filter_map(|i| targets.read(i).map(Brep::tolerance))
            .fold(f64::INFINITY, f64::min);
        let passed = |law: &LegLaw, t: f64| {
            law.ramp.is_some()
                && law
                    .at(t)
                    .iter()
                    .any(|&z| !is_radius_supported(z, resolution))
        };
        // each support's domain and periods: a foot past a periodic support's seam is moved
        // into the domain by whole periods before it is classified
        let mut frames = Vec::new();
        for side in &wide.sides {
            let domain = side.surface.natural_uv_domain_with_nurb(k)?;
            let periods = periods_of(k, &side.surface, &domain)?;
            frames.push((domain, periods));
        }
        // each side's face's holes (#24180 W19 item 2): a toe over one is on the face
        let mut holes: [Vec<LoopId>; 2] = [Vec::new(), Vec::new()];
        for (i, side) in self.sides.iter().enumerate() {
            if let (Some(face), Some(target), Some(slot)) =
                (side.face, targets.get(i), holes.get_mut(i))
            {
                *slot = hole_loops(k, target, face)?;
            }
        }
        // the faces each side's toe may run on onto past a split of its face, found the first
        // time a toe of that side is off its face ([`FootBlend::onward`])
        let onward: std::cell::RefCell<[Option<FacesWithHoles>; 2]> =
            std::cell::RefCell::new([None, None]);
        // whether the foot `p` (`uv` on support `i`) is on `face`, or on a face it runs on onto
        let on_face = |targets: &mut Toes<'_>,
                       i: usize,
                       face: FaceId,
                       uv: Point2,
                       p: Point3|
         -> Result<bool> {
            let (Some((domain, periods)), Some(target)) = (frames.get(i), targets.get(i)) else {
                return Ok(true);
            };
            let ignored = holes.get(i).map_or(&[][..], Vec::as_slice);
            if face_holds_except(k, target, face, wrapped(domain, *periods, uv), ignored)? {
                return Ok(true);
            }
            let mut slots = onward.borrow_mut();
            let Some(slot) = slots.get_mut(i) else {
                return Ok(false);
            };
            if slot.is_none() {
                let faces = self.onward(k, target, face, legs)?;
                *slot = Some(with_holes(k, target, &faces)?);
            }
            held_on_any(k, target, slot.as_deref().unwrap_or(&[]), p)
        };
        // side `i`'s toes at the legs `tried`: at the stations, each from the one before, and its
        // strip where two bodies ask for it or a toe is off its face. `search`: a leg tried for the
        // one that fits
        let read =
            |targets: &mut Toes<'_>, i: usize, tried: [f64; 2], search: bool| -> Result<SideToes> {
                let Some(face) = self.sides.get(i).and_then(|side| side.face) else {
                    return Ok(SideToes::Held(ToesRead::default()));
                };
                let laws = wide.toe_laws(k, tried, within, ends)?;
                // where each zone starts too: the whole legs' part between two may hold no station
                let mut ts = ts.clone();
                ts.extend(laws.iter().filter_map(|law| law.2.map(|ramp| ramp.full)));
                ts.sort_by(f64::total_cmp);
                ts.dedup();
                let mut near: Option<FootStation> = None;
                // whether a toe at its whole leg is on its face, and the first off it, with its station
                let (mut on, mut off) = (false, None);
                for &t in &ts {
                    let law = law_at(&laws, tried, t);
                    if passed(&law, t) {
                        continue;
                    }
                    let Some(at) = law.leg(i, t) else {
                        continue;
                    };
                    let (root, tangent) = wide.root_at(k, t)?;
                    let (p, uv, r) = match wide.foot(k, i, root, tangent, at, near.as_ref())? {
                        Ok(found) => found,
                        // (one side alone: the caller builds without asking again)
                        Err(_) if search || alone.is_some() => {
                            return Ok(SideToes::Off(root, None))
                        }
                        // two bodies: a station with no toe is refused here, not left to the build
                        Err(kind) if prove => {
                            return Ok(SideToes::Missed(Miss::Foot { t, side: i, kind }, law));
                        }
                        Err(_) => continue,
                    };
                    let mut s = near.unwrap_or(FootStation {
                        t,
                        root,
                        tangent,
                        feet: [p; 2],
                        uv: [uv; 2],
                        root_uv: [r; 2],
                    });
                    if let (Some(f), Some(u), Some(q)) =
                        (s.feet.get_mut(i), s.uv.get_mut(i), s.root_uv.get_mut(i))
                    {
                        (*f, *u, *q) = (p, uv, r);
                    }
                    near = Some(s);
                    if excused(p) {
                        continue;
                    }
                    if on_face(targets, i, face, uv, p)? {
                        on |= law.is_whole(t);
                    } else {
                        off = off.or(Some((p, t)));
                    }
                }
                // a notch may take in all of the whole legs' part: whether the toe those legs would have in
                // the zones is on the face, as for the bead's own legs ([`FootBlend::over_openings`])
                if search && off.is_some() && !on {
                    let leg = tried.get(i).copied().unwrap_or(0.0);
                    let zone = |t: &f64| !law_at(&laws, tried, *t).is_whole(*t);
                    for t in ts.iter().copied().filter(zone) {
                        let (root, tangent) = wide.root_at(k, t)?;
                        if let Ok((p, uv, _)) = wide.foot(k, i, root, tangent, leg, None)? {
                            if !excused(p) && on_face(targets, i, face, uv, p)? {
                                on = true;
                                break;
                            }
                        }
                    }
                }
                if let Some((p, t)) = off {
                    // off its face all along as far as the stations see: enough for a leg tried
                    if search && !on {
                        return Ok(SideToes::Off(p, Some(t)));
                    }
                } else if !prove {
                    return Ok(SideToes::Held(ToesRead::default()));
                }
                let Some(target) = targets.get(i) else {
                    return Ok(SideToes::Held(ToesRead::default()));
                };
                let rims = Rims::NotHoles;
                let tried = StripLegs {
                    legs: tried,
                    laws: &laws,
                };
                let strip = match wide.strip_off_face(k, i, target, face, tried, within, &rims) {
                    Ok(strip) => strip,
                    Err(e) if prove || e.is_cancelled() => return Err(e),
                    // one part, whose strip is asked for its openings only: none found
                    Err(_) => {
                        return Ok(match off {
                            Some((p, t)) => SideToes::Off(p, Some(t)),
                            None => SideToes::Held(ToesRead::default()),
                        });
                    }
                };
                wide.opened(k, i, target, strip, tried, within, off, excused, prove)
            };
        let mut told = ToesRead::default();
        // the side refused, the point named, the station with no toe, and the leg the search starts
        // from
        let mut refused: Option<(usize, Option<Point3>, Option<Miss>, f64)> = None;
        for i in 0..self.sides.len() {
            if alone.is_some_and(|only| only != i) {
                continue;
            }
            let leg = legs.get(i).copied().unwrap_or(0.0);
            // a hole that comes to the joint cuts it at any leg: none fits (one part's joint is an
            // edge, whose faces' holes lie off it)
            if let Some(target) = targets.get(i).filter(|_| prove) {
                if let Some(strip) = wide.strip_at_holes(k, i, target, legs, within)? {
                    if let Some(at) = wide.joint_cut(k, i, target, legs, within, &strip)? {
                        refused = Some((i, Some(at), None, 0.0));
                        break;
                    }
                }
            }
            match read(&mut targets, i, legs, false)? {
                SideToes::Held(side) => told.add(side),
                SideToes::NotProved(_) | SideToes::Off(..) if alone.is_some() => return Ok(None),
                SideToes::NotProved(at) => return Err(self.strip_not_proved(i, at)),
                SideToes::Off(at, t) => {
                    // where the support itself ends there, a station with no toe
                    let laws = wide.toe_laws(k, legs, within, ends)?;
                    let toe = |t: f64| {
                        let (root, tangent) = self.root_at(k, t)?;
                        let at = law_at(&laws, legs, t).leg(i, t).unwrap_or(leg);
                        self.foot(k, i, root, tangent, at, None)
                    };
                    let mut ended = None;
                    if prove {
                        // two bodies: at the station off its face
                        if let Some(t) = t {
                            if let Err(kind @ MissKind::NoToe) = toe(t)? {
                                ended = Some(Miss::Foot { t, side: i, kind });
                            }
                        }
                    } else if let Some(face) = self.sides.get(i).and_then(|s| s.face) {
                        // one part: where no station has a toe on the support past its face, nor any
                        // toe at all where the strip alone tells it is off
                        let (mut found, mut past) = (false, false);
                        for &t in ts
                            .iter()
                            .filter(|t| !passed(&law_at(&laws, legs, **t), **t))
                        {
                            match toe(t)? {
                                Ok((p, uv, _)) => {
                                    found = true;
                                    past |= !excused(p) && !on_face(&mut targets, i, face, uv, p)?;
                                }
                                Err(kind @ MissKind::NoToe) => {
                                    ended = ended.or(Some(Miss::Foot { t, side: i, kind }));
                                }
                                Err(_) => {}
                            }
                        }
                        if past || (t.is_none() && found) {
                            ended = None;
                        }
                    }
                    refused = Some((i, ended.is_none().then_some(at), ended, leg));
                }
                // two bodies: a station with no toe is refused here, not left to the build, its
                // leg proved over the segments the build proves (the whole joint's for no spans)
                SideToes::Missed(miss, law) => {
                    let missed = self.law_refusal(k, miss, &self.segments_of(within), law)?;
                    // a leg that fits on the supports' surfaces: searched on the faces too,
                    // from it down, as for a toe off its face
                    match (miss, missed.fit()) {
                        (
                            Miss::Foot {
                                kind: MissKind::NoToe,
                                ..
                            },
                            Some(fit),
                        ) if fit.size > 0.0 => {
                            refused = Some((i, None, Some(miss), fit.size));
                        }
                        _ => return Err(missed),
                    }
                }
            }
            if refused.is_some() {
                break;
            }
        }
        let Some((i, foot, no_toe, z)) = refused else {
            return Ok(Some(told));
        };
        let face = self.sides.get(i).and_then(|s| s.face);
        // of the leg found, not of the leg asked: a face far shorter than the leg asked still
        // gets its fit
        let (mut lo, mut hi) = (0.0_f64, z);
        // where the strip's proof did not finish at a leg tried (an edge of the face at about
        // that leg's reach, enclosed no tighter within the budget): that leg is not shown to
        // hold, and the halving goes on below it; it stops once the bracket is within the
        // strip's margin, as each such leg spends the whole budget
        let mut unproved: Option<Point3> = None;
        for _ in 0..FIT_STEPS {
            if hi - lo <= LEG_FIT_BRACKET * (1.0 + hi) {
                break;
            }
            if unproved.is_some() && hi - lo <= strip_margin(hi) {
                break;
            }
            let mid = 0.5 * (lo + hi);
            let mut tried = legs;
            if let Some(own) = tried.get_mut(i) {
                *own = mid;
            }
            match read(&mut targets, i, tried, true)? {
                SideToes::Held(_) => lo = mid,
                SideToes::Off(..) | SideToes::Missed(..) => hi = mid,
                SideToes::NotProved(at) => {
                    unproved = Some(at);
                    hi = mid;
                }
            }
        }
        // no leg proved to hold, and one left unproved: the strip is refused as not proved
        if let Some(at) = unproved.filter(|_| lo <= 0.0) {
            return Err(self.strip_not_proved(i, at));
        }
        // a toe holds up to the face's tolerance past its edge: the fit named is that much
        // less, as the exact bead's (`weld_bead`'s `toes_on_faces`), which puts the toe on the
        // face itself where the face's edge is square to the toe's travel and no farther past
        // it than the tolerance elsewhere
        let target = targets.read(i);
        if let (Some(face), Some(target)) = (face, target) {
            lo = (lo - target.face(face)?.tolerance).max(0.0);
        }
        // a leg below the body's resolution is refused for its size before the toes are read
        // (`weld_bead::bead_body`'s first pass), so a retry at it would not build: no leg fits
        if !is_radius_supported(lo, target.map_or(0.0, Brep::tolerance)) {
            lo = 0.0;
        }
        // a station with no toe: refused as the build refuses it, with the leg found here
        if let (None, Some(miss)) = (foot, no_toe) {
            // (one part: no leg found is not a proof that none fits)
            let fit = Some(lo).filter(|lo| prove || *lo > 0.0);
            return Err(self.miss_error(miss, fit).into_error());
        }
        let edge = self.edge.map(TargetEdge::of_target);
        // a face id alone does not say which of two bodies it is a face of
        let face = face.filter(|_| !self.bodies);
        Err(Failure::new(
            OP,
            BlendFailure::NoRoom(crate::error::blend::NoRoomReason::LegPastFace),
        )
        .or_at(Site {
            edge,
            face: face.map(crate::error::TargetFace::of_target),
            at: foot,
            ..Site::default()
        })
        .with_fit(Fit::closed(lo, FitMeasure::Leg, Bound::AtMost, edge))
        .into_error())
    }

    /// Whether the bead is built over what `strip` read under side `i`'s toe at the legs `legs`:
    /// `off` the first station's toe off the face, with its station.
    /// Refused ([`SideToes::Off`]): a piece of the boundary in the strip that is not proved to fall away
    /// ([`rims_fall_away`]), an opening that cuts the joint ([`FootBlend::joint_cut`]), and a toe
    /// past the face's own end ([`FootBlend::over_openings`]). A proof that stopped, or a
    /// curved support's strip with no
    /// enclosure to tell what lies in it, is no opening shown: refused as it was. Else the places
    /// are those of [`StripRead::places`]; on one part a piece where `excused` holds is no matter.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and of [`rims_fall_away`].
    #[allow(clippy::too_many_arguments)]
    fn opened(
        &self,
        k: &Kernel,
        i: usize,
        target: &mut Brep,
        mut strip: StripRead,
        legs: StripLegs<'_>,
        within: &[[f64; 2]],
        off: Option<(Point3, f64)>,
        excused: &dyn Fn(Point3) -> bool,
        prove: bool,
    ) -> Result<SideToes> {
        if !prove {
            strip.hits.retain(|hit| !excused(hit.at));
        }
        let unknown = if strip.loose {
            strip.hits.first().map(|hit| hit.at)
        } else {
            None
        };
        if let Some(at) = unknown.or_else(|| strip.anchor.filter(|_| strip.hits.is_empty())) {
            return Ok(SideToes::Off(at, None));
        }
        if let Some(at) = strip.stopped {
            return Ok(match off {
                Some((p, t)) if !prove => SideToes::Off(p, Some(t)),
                _ => SideToes::NotProved(at),
            });
        }
        let rims = strip.rims();
        let falls = if rims.is_empty() {
            Vec::new()
        } else {
            rims_fall_away(k, target, &rims)?
        };
        let falls_at = |hit: &StripHit| {
            hit.rim
                .is_some_and(|eu| rims.iter().zip(&falls).any(|(&r, &falls)| falls && r == eu))
        };
        let mut open = None;
        for hit in strip.hits.iter().filter(|hit| !falls_at(hit)) {
            if hit.proved {
                return Ok(SideToes::Off(hit.at, None));
            }
            open = open.or(Some(hit.at));
        }
        if let Some(at) = open {
            return Ok(match off {
                Some((p, t)) if !prove => SideToes::Off(p, Some(t)),
                _ => SideToes::NotProved(at),
            });
        }
        if let Some(at) = self.joint_cut(k, i, target, legs.legs, within, &strip)? {
            return Ok(SideToes::Off(at, None));
        }
        if let Some((p, t)) = off {
            if !self.over_openings(k, i, target, &strip, legs, within, t)? {
                return Ok(SideToes::Off(p, Some(t)));
            }
        }
        Ok(SideToes::Held(ToesRead {
            past: off.is_some() || !strip.hits.is_empty(),
            places: Some(strip.places(self.ring())),
        }))
    }

    /// Whether side `i`'s toe, off its face at the station `off`, runs over openings of the face, so
    /// that the bead keeps its legs, or past the face's own end, so that the leg that fits along all
    /// of the weld is searched. The one place where this is decided, for the weld as a whole.
    ///
    /// The face's own end is an edge that ends it along the joint. Over openings (a notch, a cut that
    /// runs out at the end, a corner cut off): somewhere the toe is on the face and the edge that ends
    /// the face there lies clear of the toe all along. Past its own end: the toe is on the face
    /// nowhere, or only where the edge that ends it is one the toe runs past elsewhere (an outer edge
    /// at a slant to the joint). The edges the toe runs past are those `strip` found within the leg;
    /// one that comes to an end of the joint itself (the face ends there as the joint does, at an angle
    /// or not) is none of them, as no leg fits beside it. A toe past its edge by no more than the strip's margins, which finds no
    /// edge, is past it all the same.
    ///
    /// # Errors
    ///
    /// Those of the topology, the evaluations and the classification.
    #[allow(clippy::too_many_arguments)]
    fn over_openings(
        &self,
        k: &Kernel,
        i: usize,
        target: &mut Brep,
        strip: &StripRead,
        legs: StripLegs<'_>,
        within: &[[f64; 2]],
        off: f64,
    ) -> Result<bool> {
        let Some(face) = self.sides.get(i).and_then(|side| side.face) else {
            return Ok(true);
        };
        // the stretches of the joint the edges within the leg run along
        let mut short: Vec<[f64; 2]> = Vec::new();
        for eu in strip.rims() {
            if let Some(e) = eu1::edge(target, eu)? {
                short.extend(self.runs_along(k, target, e, 2.0 * strip.eta)?);
            }
        }
        // where such an edge ends, or crosses the toe's line
        // (at the whole legs in the shaped ends' zones too: there the toe itself runs back to the joint)
        let leg = legs.legs.get(i).copied().unwrap_or(0.0);
        let mut cuts: Vec<f64> = short.iter().flatten().copied().collect();
        for hit in strip.hits.iter().filter(|hit| !hit.proved) {
            let (t, from) = self.reach_of(k, hit)?;
            if from > legs.at(i, t) - 2.0 * strip.eta {
                cuts.push(t);
            }
        }
        let faces = self.faces_under(k, target, face, legs.legs)?;
        let mut on_face = |t: f64, z: f64| -> Result<bool> {
            let (root, tangent) = self.root_at(k, t)?;
            match self.foot(k, i, root, tangent, z, None)? {
                Ok((p, ..)) => held_on_any(k, target, &faces, p),
                Err(_) => Ok(false),
            }
        };
        let barely = on_face(
            off,
            (legs.at(i, off) - 2.0 * strip.eta).max(0.5 * legs.at(i, off)),
        )?;
        let whole = [[self.interval.min(), self.interval.max()]];
        let spans: &[[f64; 2]] = if within.is_empty() { &whole } else { within };
        for &[a, b] in spans {
            let mut stations = vec![a, b];
            stations.extend(cuts.iter().filter(|&t| (a..=b).contains(t)));
            stations.sort_by(f64::total_cmp);
            for pair in stations.windows(2) {
                let &[from, to] = pair else { continue };
                let t = 0.5 * (from + to);
                if to - from <= 2.0 * strip.margin
                    || short.iter().any(|&[lo, hi]| lo <= t && t <= hi)
                    || (barely && from <= off && off <= to)
                {
                    continue;
                }
                if on_face(t, leg)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The stretches of the joint edge `e` of `target` runs along, as pairs of stations: those of its
    /// points nearest the joint, taken at [`EDGE_PIECES`] equal pieces of it (a straight edge beside
    /// a straight joint runs along just what its ends say). None for an edge that comes within `near`
    /// of an end of the joint (the side of a plate another crosses at an angle), or one not read.
    ///
    /// # Errors
    ///
    /// Those of the topology, the evaluations and the drop.
    fn runs_along(&self, k: &Kernel, target: &Brep, e: EdgeId, near: f64) -> Result<Vec<[f64; 2]>> {
        use crate::geom::global_solver::SolverOperation;
        let Some(curve) = edge::curve(target, e)? else {
            return Ok(Vec::new());
        };
        let range = edge::interval(target, e)?;
        let nearest = |on: &Curve, over: &Extent1d, p: Point3| {
            on.drop_point(k, over, p, None, 1e-9, None, SolverOperation::Minimize)
        };
        let (lo, hi) = (self.interval.min(), self.interval.max());
        if !self.closed {
            for t in [lo, hi] {
                let at = nearest(curve, &range, self.root_at(k, t)?.0)?;
                if !at.success || at.distance <= near {
                    return Ok(Vec::new());
                }
            }
        }
        let mut stations = Vec::new();
        for j in 0..=EDGE_PIECES {
            let p =
                curve.evaluate_point(k, range.evaluate(f64::from(j) / f64::from(EDGE_PIECES)))?;
            let on = nearest(&self.curve, &self.interval, p)?;
            if !on.success {
                return Ok(Vec::new());
            }
            stations.push(on.parameter);
        }
        let mut runs = Vec::new();
        for pair in stations.windows(2) {
            let &[s, t] = pair else { continue };
            let (from, to) = (s.min(t), s.max(t));
            // across a closed joint's seam
            if self.closed && to - from > 0.5 * (hi - lo) {
                runs.extend([[lo, from], [to, hi]]);
            } else {
                runs.push([from, to]);
            }
        }
        Ok(runs)
    }

    /// `face` of `target` and the faces it runs on onto past a split ([`FootBlend::onward`]), each
    /// with its holes.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::onward`] and of the holes' reading.
    fn faces_under(
        &self,
        k: &Kernel,
        target: &mut Brep,
        face: FaceId,
        legs: [f64; 2],
    ) -> Result<FacesWithHoles> {
        let mut faces = vec![face];
        faces.extend(self.onward(k, target, face, legs)?);
        with_holes(k, target, &faces)
    }

    /// The station of `hit`'s middle on the joint, and how far its point is from the root there.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn reach_of(&self, k: &Kernel, hit: &StripHit) -> Result<(f64, f64)> {
        let t = hit.ts.mid();
        let t = t.max(self.interval.min()).min(self.interval.max());
        Ok((t, hit.at.distance(self.root_at(k, t)?.0)))
    }

    /// A point of the joint where an opening of side `i`'s face of `target` (and of the faces it
    /// runs on onto) cuts it, over the spans `within`: at the middle of each piece of a span between
    /// the stations where `strip` found the face's boundary at the joint.
    ///
    /// Asked out on the face, not at the root: the edge of a cut-out may lie along the joint (flush
    /// with a web's side), and the root is on that edge, so on the face. Out by twice the strip's
    /// margin, which is [`WELD_FIT_TOLERANCE`] or the tolerance of an edge known less closely: the
    /// proof takes an edge within one margin of the joint for the joint's own, and the point is a
    /// margin clear of any such edge (at a leg so small that the margin is a share of it, by
    /// `SIDE_STEP`, as [`FootBlend::of_faces`] steps: no leg closes a cut). At
    /// the root still: a piece no longer than that step, and one
    /// beside an end of its span where the face ends just past it (the joint's own end, a span that
    /// starts at an opening) and no longer than twenty of those steps, as a face's end that leans
    /// comes to the joint there too and cuts nothing.
    ///
    /// The holes are left out of the face, but for a `strip` read at them
    /// ([`FootBlend::strip_at_holes`]): there one that comes to the joint cuts it, and every span is
    /// asked, as one may lie in a hole with no rim of it in the strip. Out in every piece then, at the
    /// joint's own ends too: a point off the face whatever its holes is no cut, so an end that leans
    /// is none.
    ///
    /// # Errors
    ///
    /// Those of the evaluations, of [`FootBlend::onward`] and of the classification.
    fn joint_cut(
        &self,
        k: &Kernel,
        i: usize,
        target: &mut Brep,
        legs: [f64; 2],
        within: &[[f64; 2]],
        strip: &StripRead,
    ) -> Result<Option<Point3>> {
        let face = self.sides.get(i).and_then(|side| side.face);
        let (Some(face), false) = (face, strip.hits.is_empty() && !strip.holes) else {
            return Ok(None);
        };
        let mut roots = Vec::new();
        for hit in strip.hits.iter().filter(|hit| !hit.proved) {
            let (t, from) = self.reach_of(k, hit)?;
            if from < 2.0 * strip.eta {
                roots.push(t);
            }
        }
        let faces = self.faces_under(k, target, face, legs)?;
        // the same faces with their holes open
        let open: Option<FacesWithHoles> = strip
            .holes
            .then(|| faces.iter().map(|&(f, _)| (f, Vec::new())).collect());
        let (lo, hi) = (self.interval.min(), self.interval.max());
        let whole = [[lo, hi]];
        let spans: &[[f64; 2]] = if within.is_empty() { &whole } else { within };
        let step = 2.0 * strip.margin;
        for &[a, b] in spans {
            // whether the face ends just past the span's start, and just past its end
            let mut ends = [true; 2];
            for (end, t) in ends.iter_mut().zip([a - step, b + step]) {
                if lo < t && t < hi {
                    *end = !held_on_any(k, target, &faces, self.root_at(k, t)?.0)?;
                }
            }
            let mut stations = vec![a, b];
            stations.extend(roots.iter().filter(|&t| (a..=b).contains(t)));
            stations.sort_by(f64::total_cmp);
            for pair in stations.windows(2) {
                let &[from, to] = pair else { continue };
                let (root, tangent) = self.root_at(k, 0.5 * (from + to))?;
                // (a piece at both ends is the whole span: no edge comes to the joint in it)
                let leans = match [from - a <= step, b - to <= step] {
                    [true, false] => ends[0],
                    [false, true] => ends[1],
                    _ => false,
                };
                let out = (2.0 * strip.eta).max(SIDE_STEP);
                // (a piece ten steps long to its middle has room for a lean of 84 degrees, as in
                // `of_faces`)
                // (in mm: `from` and `to` are the joint's parameter)
                let long = self.root_at(k, from)?.0.distance(self.root_at(k, to)?.0);
                let leans = leans && open.is_none() && long <= 20.0 * out;
                let asked = if leans || to - from <= step {
                    root
                } else {
                    match self.foot(k, i, root, tangent, out, None)? {
                        Ok((p, ..)) => p,
                        Err(_) => root,
                    }
                };
                let on = held_on_any(k, target, &faces, asked)?;
                let cut = match &open {
                    Some(open) => on && !held_on_any(k, target, open, asked)?,
                    None => !on,
                };
                if cut {
                    return Ok(Some(root));
                }
            }
        }
        Ok(None)
    }

    /// The shaped ends' zones a weld's toes are checked under ([`Self::toes_on_faces_except`]):
    /// the segments with a leg law of each span of `within` (none: the whole interval), as
    /// [`FootBlend::add_span_capped`] cuts them for the shapes [`FootBlend::span_shapes`]
    /// gives each span from the ends `ends` (square across a closed joint's seam and at a
    /// corner), and none on a ring. Each zone is the one a flat bead of the legs `legs` takes: a zone's length is
    /// the whole section's height or reach at the span's end, the most of the section's
    /// points, which a concave arc (between the chord and the root) leaves at the feet and a
    /// convex one raises, so the flat zone is the shortest of any sagitta, and its share at
    /// each station the largest. A span whose zones are not made (too short for them, or a
    /// station refused) is checked at its whole legs: the build refuses it.
    ///
    /// # Errors
    ///
    /// The defects of the lengths and the end sections, and a cancel or a spent budget
    /// ([`SolidError::is_cancelled`]) met while cutting them.
    fn toe_laws(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        within: &[[f64; 2]],
        ends: [BeadEnd; 2],
    ) -> Result<Vec<(f64, f64, Option<FootRamp>)>> {
        if ends == [BeadEnd::Square; 2] {
            return Ok(Vec::new());
        }
        let whole = [[self.interval.min(), self.interval.max()]];
        let spans: &[[f64; 2]] = if within.is_empty() { &whole } else { within };
        let mut laws = Vec::new();
        for (j, &span) in spans.iter().enumerate() {
            if self.cuts(span).1 {
                continue;
            }
            let shapes = self.span_shapes(spans, j, ends);
            match self.span_segments(k, legs, BeadFace::Arc(0.0), span, shapes) {
                Ok(segments) => laws.extend(segments.into_iter().filter(|s| s.2.is_some())),
                Err(e) if e.is_cancelled() => return Err(e),
                Err(e) if !e.is_defect() => {}
                Err(e) => return Err(e),
            }
        }
        Ok(laws)
    }

    /// Refuses a convex arc where another face of `target` stands over the bead beyond a toe
    /// (an undercut lip, a dovetail, a hem): what the supports' own surfaces do not answer
    /// ([`FootBlend::arc_unproved`]). Below the overhang bound the arc lies on the root's side
    /// of each toe's normal in the station's plane, and on the bead's side of each support's
    /// tangent there. So in that plane a face reaches the arc only across one of the two
    /// toes' normals, between the toe and the point where the two normals meet: beyond that
    /// point a toe's normal runs on the far side of the other's. It is taken no longer than
    /// the chord (the arc, less than a half turn, stays within the chord of either toe), and
    /// as long as the chord where the normals do not meet on the bead's side.
    ///
    /// At [`FootBlend::check_stations`] of `within` (sampled, as the toes on their faces are:
    /// [`FootBlend::toes_on_faces`]; stations not made are skipped, the build refuses them)
    /// each of those two segments is solved against every face of the part
    /// ([`crate::query::brep::face_hits`]). The first face it meets past the toe has to be
    /// the other support's (beyond it is the part's material, not the bead), or it meets
    /// none. Past the toe: farther than the smallest size the body builds (eight times its
    /// tolerance), and not the support the segment starts on, which a plane's or a convex
    /// support's normal does not meet again. The solve may make trim curves in the part it
    /// runs on, so it runs on an exact copy of the part, which is dropped
    /// ([`Brep::with_rollback_untouched`]): one copy per segment, so each answer is the same
    /// whatever was solved before it. `target` is left as it came in.
    ///
    /// For an arc on supports where its bound is proved ([`FootBlend::convex_gate`]).
    /// Nothing is checked on a straight edge between two planes, where the bead is the
    /// planar bead's.
    ///
    /// # Errors
    ///
    /// [`crate::error::blend::WeldGap::FaceBeyondToe`] naming the edge, the face met and the
    /// point; a defect where a support has no normal at its foot or its normal lies along
    /// the joint; those of the stations, the copy and the solves.
    pub fn toe_normals_clear(
        &self,
        k: &Kernel,
        target: &mut Brep,
        legs: [f64; 2],
        within: &[[f64; 2]],
    ) -> Result<()> {
        self.toe_normals_clear_except(k, target, legs, within, &|_| false)
    }

    /// [`FootBlend::toe_normals_clear`], a face met where `excused` holds not counted: where
    /// the bead is cut afterwards (a neighbour's wall at an inside corner below 90 degrees,
    /// whose face stands over this bead near the corner). Only that hit is passed over: a
    /// face met farther along the same toe's normal, outside the cut, still refuses.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::toe_normals_clear`].
    pub fn toe_normals_clear_except(
        &self,
        k: &Kernel,
        target: &mut Brep,
        legs: [f64; 2],
        within: &[[f64; 2]],
        excused: &dyn Fn(Point3) -> bool,
    ) -> Result<()> {
        use crate::query::brep::{face_hits, Ray};
        check_legs(legs)?;
        if self.planar.is_some() {
            return Ok(());
        }
        let past = 8.0 * target.tolerance();
        let ts = self.check_stations(within)?;
        let mut near: Option<FootStation> = None;
        for &t in &ts {
            let Ok(s) = self.try_station(k, t, legs, near.as_ref())? else {
                continue;
            };
            near = Some(s);
            let [a, b] = s.feet;
            let chord = a.distance(b);
            let along = s.tangent.unitize()?;
            // each toe's normal in the station's plane, towards the side the other toe is on
            let mut normals = [along; 2];
            for (i, (normal, other)) in normals.iter_mut().zip([b, a]).enumerate() {
                let (Some(side), Some(&uv), Some(&foot)) =
                    (self.sides.get(i), s.uv.get(i), s.feet.get(i))
                else {
                    return Err(defect(
                        "a station whose toes' normals are read lacked a side, a foot or a foot's parameters, though every station is built with both of each",
                    ));
                };
                let n = normal_at(k, &side.surface, uv)?.ok_or_else(|| {
                    defect("a support's surface had no normal at a toe whose normal is read")
                })?;
                let Ok(mut m) = (n - along * n.dot(along)).unitize() else {
                    return Err(defect(
                        "a support's normal at a foot lay along the joint's tangent",
                    ));
                };
                if m.dot(other - foot) < 0.0 {
                    m *= -1.0;
                }
                *normal = m;
            }
            let [m1, m2] = normals;
            // where the two normals meet, a + s1 m1 = b + s2 m2: each segment's length
            let (across, turn) = (b - a, m1.cross(m2).dot(along));
            let reach = |product: Vec3| {
                let to_meet = product.dot(along) / turn;
                if to_meet.is_finite() && to_meet > 0.0 {
                    to_meet.min(chord)
                } else {
                    chord
                }
            };
            let segments = [
                (a, m1, reach(across.cross(m2))),
                (b, m2, reach(across.cross(m1))),
            ];
            for (i, (toe, normal, length)) in segments.into_iter().enumerate() {
                let own = self.sides.get(i).and_then(|side| side.face);
                let other = self.sides.get(1 - i).and_then(|side| side.face);
                let ray = Ray::new(toe, normal)?;
                let hits =
                    target.with_rollback_untouched(|copy| face_hits(k, copy, ray), |_| false)?;
                // the faces met where the bead is kept: a face where it is cut afterwards is
                // passed over, and the next face along the ray still counts
                let mut met = hits.iter().filter(|hit| {
                    hit.distance > past && Some(hit.face) != own && !excused(hit.point)
                });
                let Some(first) = met.next() else {
                    continue;
                };
                // (an edge or a vertex is a hit of each face there, at one distance)
                let at_support = Some(first.face) == other
                    || met
                        .take_while(|hit| hit.distance <= first.distance + past)
                        .any(|hit| Some(hit.face) == other);
                if first.distance > length || at_support {
                    continue;
                }
                let gap = crate::error::blend::WeldGap::FaceBeyondToe;
                return Err(Failure::new(OP, BlendFailure::WeldNotBuilt(gap))
                    .or_at(Site {
                        edge: self.edge.map(TargetEdge::of_target),
                        face: Some(crate::error::TargetFace::of_target(first.face)),
                        at: Some(first.point),
                        ..Site::default()
                    })
                    .into_error());
            }
        }
        Ok(())
    }
}

/// The margin of the strip's proof (`FootBlend::strip_off_face`): the bead's fit tolerance
/// ([`WELD_FIT_TOLERANCE`]), the least the bead is made to, or an eighth of the leg where
/// that is less (so the proof's band is never empty).
fn strip_margin(z: f64) -> f64 {
    WELD_FIT_TOLERANCE.min(0.125 * z)
}

/// The most pairs of a boundary edge's piece and a piece of the joint
/// [`FootBlend::strip_off_face`] looks at for one face. At it the proof stops: between two parts
/// the strip is refused as not proved (`WeldGap::StripNotProved`, not as off the face), on one
/// part the bead is built and told with no place for what was not looked at
/// ([`FootBlend::strip_unproved_on`]). Far past what a face's edges take, halved from their spans:
/// none for an edge farther off than the leg, a few hundred for a straight one near the joint, up
/// to some thousands for a round one beside it, about 40000 for a rim of radius 3000 right at the
/// toe. An edge of a curved face lying on a curved root as another curve than the joint costs the
/// most (its pieces must fit inside the margin, a share of the leg), and more as the leg shrinks:
/// the bead body itself refuses the legs this limit refuses there.
const STRIP_PAIRS: usize = 1 << 17;

/// The most stations and pieces [`FootBlend::strip_cover`] makes and proves for one strip
/// before it gives up on enclosing it (the strip is then not enclosed and no pair is cleared
/// by it, as where a piece's chain is not proved). It bounds the cover's cost as
/// [`STRIP_PAIRS`] bounds the pairs'; the cover is made again for each leg the search for one
/// that fits tries.
const STRIP_COVER_PIECES: usize = 1 << 14;

/// The least `|v|` over an enclosure `v` (each component's least magnitude), rounded down.
fn ivl_least(v: crate::blend::fillet_section::series::V3<Ivl>) -> f64 {
    let m = [v.x.mig(), v.y.mig(), v.z.mig()];
    (m.iter().map(|c| c * c).sum::<f64>()).sqrt() * (1.0 - 4.0 * f64::EPSILON)
}

/// The parameter range `[a, b]` cut at the `knots` inside it: the B-spline form's spans,
/// where the proof starts (it halves from there as it needs, so the pieces do not grow in
/// number as the leg shrinks).
fn pieces_of(knots: &[f64], a: f64, b: f64) -> Vec<[f64; 2]> {
    let mut cuts = vec![a];
    for &u in knots {
        if u > a && u < b && cuts.last().is_some_and(|&l| u > l) {
            cuts.push(u);
        }
    }
    cuts.push(b);
    cuts.windows(2)
        .filter_map(|w| match *w {
            [p, q] if q > p => Some([p, q]),
            _ => None,
        })
        .collect()
}

/// What [`FootBlend::strip_off_face`] found for a pair of an edge's piece and a joint's.
enum StripPair {
    /// No point of the edge's piece is in the strip's band from the joint's piece.
    Clear,
    /// A point of the edge's piece is proved in the band: the face's boundary crosses it. On
    /// a curved support, in the band's distances and stations and not shown off the strip by
    /// its enclosure (none made, or a box over it): conservative, the leg searched is then
    /// one the enclosure clears, smaller than the face may allow, never larger.
    Off,
    /// Neither, yet: halve.
    Split,
    /// On the band's edge as closely as numbers tell, all along the edge's piece: neither, and
    /// halving would not decide it (an edge that lies along the band's edge, a round notch's top
    /// on it).
    Along,
}

/// A piece of the face's boundary found in a strip, or not decided
/// ([`FootBlend::strip_off_faces`]).
#[derive(Debug, Clone, Copy)]
struct StripHit {
    /// The joint's stations its points have (the joint's piece, where not decided).
    ts: Ivl,
    /// Its middle.
    at: Point3,
    /// Proved in the strip; else halved down to rounding, or read on the band's edge to rounding
    /// ([`StripPair::Along`]), with neither shown: where the boundary
    /// crosses the band's edge, at the toe or at the root.
    proved: bool,
    /// The face's use of its edge.
    rim: Option<EdgeuseId>,
}

/// The equal pieces of an edge its stations along a joint are read at ([`FootBlend::runs_along`]): a
/// closed one's follow each other by less than half a turn.
const EDGE_PIECES: u32 = 8;

/// How a bead's toes lie on their faces where the bead is built
/// ([`FootBlend::toes_on_faces_except`]).
#[derive(Debug, Clone, Default)]
pub struct ToesRead {
    /// A point of the face's boundary for each opening under a toe the bead is built over; `None`
    /// where every toe was on its face at the stations and nothing between them was asked.
    pub places: Option<Vec<Point3>>,
    /// A toe runs past its face: the bead is built on its planes whole
    /// ([`FootBlend::on_whole_planes`]).
    pub past: bool,
}

impl ToesRead {
    /// This side's and the other's.
    fn add(&mut self, side: Self) {
        self.past |= side.past;
        if let Some(places) = side.places {
            self.places.get_or_insert_with(Vec::new).extend(places);
        }
    }
}

/// The legs a strip is read at ([`FootBlend::strip_off_faces`]): the weld's `legs`, and in a shaped
/// end's zone those of its law ([`FootBlend::toe_laws`]).
#[derive(Clone, Copy)]
struct StripLegs<'a> {
    legs: [f64; 2],
    laws: &'a [(f64, f64, Option<FootRamp>)],
}

impl StripLegs<'_> {
    /// The same legs all along.
    const fn whole(legs: [f64; 2]) -> Self {
        Self { legs, laws: &[] }
    }

    /// Support `i`'s leg at the station `t`.
    fn at(&self, i: usize, t: f64) -> f64 {
        law_at(self.laws, self.legs, t).leg(i, t).unwrap_or(0.0)
    }

    /// Support `i`'s leg over the stations `t`, all in one span, enclosed. Over a span the leg
    /// rises from one end, stands whole and falls to the other, never the other way round: its
    /// least is at an end of `t`, and its most is there too inside one zone and the whole leg
    /// elsewhere. Rounded outward past the few roundings of a share.
    fn over(&self, i: usize, t: Ivl) -> Ivl {
        let whole = self.legs.get(i).copied().unwrap_or(0.0);
        if self.laws.is_empty() {
            return Ivl::from(whole);
        }
        let (a, b) = (self.at(i, t.lo), self.at(i, t.hi));
        let in_zone = |&(p, q, _): &(f64, f64, Option<FootRamp>)| p <= t.lo && t.hi <= q;
        let most = if self.laws.iter().any(in_zone) {
            a.max(b)
        } else {
            whole
        };
        let rounding = 16.0 * f64::EPSILON * whole;
        Ivl::new((a.min(b) - rounding).max(0.0), (most + rounding).min(whole))
    }
}

/// How one side's toe lies on its face at a leg ([`FootBlend::toes_held`]).
enum SideToes {
    /// On it, or over openings the bead is built over.
    Held(ToesRead),
    /// Off it, so refused: the point named, with its station where that is a station's toe.
    Off(Point3, Option<f64>),
    /// Not proved either way, at this point.
    NotProved(Point3),
    /// A station with no toe, under this law.
    Missed(Miss, LegLaw),
}

/// What [`FootBlend::strip_off_faces`] read of a support's strip.
#[derive(Debug, Default)]
struct StripRead {
    /// Every piece of the boundary in the strip or not decided, in no order.
    hits: Vec<StripHit>,
    /// A span's own point ([`FootBlend::strip_off_faces`]) off the face, or its root where that
    /// point is not made.
    anchor: Option<Point3>,
    /// Where the proof stopped at its limit ([`STRIP_PAIRS`]): what was left is not known.
    stopped: Option<Point3>,
    /// The strip of a curved support was asked for its enclosure and has none
    /// ([`FootBlend::strip_cover`]): a piece read in the strip may lie off it, behind the root.
    loose: bool,
    /// The band's margin at the root and at the toe: the most of those of the edges that come
    /// within the leg.
    eta: f64,
    /// The band's margin at a span's end, in the joint's parameter: the most of those of the edges
    /// that come within the leg.
    margin: f64,
    /// Read at the rims of the holes only ([`FootBlend::strip_at_holes`]).
    holes: bool,
}

impl StripRead {
    /// Whether the strip is proved on its face: nothing of the boundary in it, and nothing left open.
    fn held(&self) -> bool {
        self.hits.is_empty() && self.anchor.is_none() && self.stopped.is_none()
    }

    /// The edges of the face its pieces are of, each once.
    fn rims(&self) -> Vec<EdgeuseId> {
        let mut rims: Vec<EdgeuseId> = Vec::new();
        for eu in self.hits.iter().filter_map(|hit| hit.rim) {
            if !rims.contains(&eu) {
                rims.push(eu);
            }
        }
        rims
    }

    /// The places along the joint where the strip is off its face or not proved on it, each named
    /// by a point of the face's boundary there (one proved off, where it has one): the pieces whose
    /// stations meet are one place, across the seam of a joint that is a ring (`ring` its
    /// interval) too. A gap no longer than the margins of two ends does not part them, as nothing
    /// is asked there.
    fn places(&self, ring: Option<[f64; 2]>) -> Vec<Point3> {
        let apart = 2.0 * self.margin;
        let mut hits: Vec<&StripHit> = self.hits.iter().collect();
        hits.sort_by(|a, b| a.ts.lo.total_cmp(&b.ts.lo));
        // each place's first and last station, and the piece that names it
        let mut places: Vec<([f64; 2], &StripHit)> = Vec::new();
        for hit in hits {
            match places.last_mut() {
                Some(([_, to], named)) if hit.ts.lo <= *to + apart => {
                    *to = to.max(hit.ts.hi);
                    if hit.proved && !named.proved {
                        *named = hit;
                    }
                }
                _ => places.push(([hit.ts.lo, hit.ts.hi], hit)),
            }
        }
        if let (Some([lo, hi]), [([from, _], _), .., ([_, to], _)]) = (ring, places.as_slice()) {
            if *from <= lo + apart && *to >= hi - apart {
                places.pop();
            }
        }
        if places.is_empty() {
            return self.anchor.into_iter().collect();
        }
        places.into_iter().map(|(_, hit)| hit.at).collect()
    }
}

/// The bodies whose faces a foot blend's toes are classified on
/// ([`FootBlend::toes_on_faces`]): one part both supports' faces are faces of, or each
/// support's face on its own body ([`FootBlend::toes_on_bodies`]). Mutable because the
/// classification may run on an exact copy of the part (`weld_bead`'s `face_holds`), which
/// leaves the part as it came in.
enum Toes<'a> {
    One(&'a mut Brep),
    Two([&'a mut Brep; 2]),
}

impl Toes<'_> {
    /// Support `i`'s body.
    fn get(&mut self, i: usize) -> Option<&mut Brep> {
        match self {
            Toes::One(target) => (i < 2).then_some(&mut **target),
            Toes::Two(targets) => targets.get_mut(i).map(|target| &mut **target),
        }
    }

    /// Support `i`'s body, to read.
    fn read(&self, i: usize) -> Option<&Brep> {
        match self {
            Toes::One(target) => (i < 2).then_some(&**target),
            Toes::Two(targets) => targets.get(i).map(|target| &**target),
        }
    }
}

/// The strip of a support over the whole joint, enclosed: boxes of space, each with the piece
/// of the leader it holds the strip's points over (`[t0, t1]`), from the chains from the root
/// to the toe ([`FootBlend::prove_chain`]); together they hold every point of the strip at
/// every station, from the root (the points nearer it than the chain's first box, in a ball
/// about the joint) to the toe.
#[derive(Debug, Default)]
struct StripCover {
    boxes: Vec<([f64; 2], crate::blend::fillet_section::series::V3<Ivl>)>,
    /// How far the support's form, whose strip the boxes enclose, may be from the support:
    /// a procedural blend's net is within its certified bound of the definition the face's
    /// edges lie on ([`crate::surface::procedural_blend::ProceduralBlend::bound`]); every
    /// other form the proof takes is the surface itself (0).
    widen: f64,
}

impl StripCover {
    /// Whether points `p`, each within `pad` of an edge's curve (the edge's and the face's
    /// tolerances), lie outside every box over the stations `ts`, the points taken that far
    /// and the form's distance from the support ([`StripCover::widen`]) farther about them.
    /// Not where no box is over `ts`: a gap clears nothing. One box over `ts` is enough to
    /// ask, because the boxes cover the whole joint: the pieces they are made over run from
    /// station to station ([`FootBlend::check_stations`]), each starting where the one
    /// before it ends. Not for a pad that is not finite and non-negative.
    fn clears(&self, p: crate::blend::fillet_section::series::V3<Ivl>, ts: Ivl, pad: f64) -> bool {
        use crate::blend::fillet_section::series::V3;
        let pad = pad + self.widen;
        if !(pad.is_finite() && pad >= 0.0) {
            return false;
        }
        let grow = Ivl::new(-pad, pad);
        let p = V3 {
            x: p.x + grow,
            y: p.y + grow,
            z: p.z + grow,
        };
        let apart = |a: Ivl, b: Ivl| a.hi < b.lo || b.hi < a.lo;
        let mut over = false;
        for (_, b) in self
            .boxes
            .iter()
            .filter(|([t0, t1], _)| *t0 <= ts.hi && ts.lo <= *t1)
        {
            over = true;
            if !(apart(b.x, p.x) || apart(b.y, p.y) || apart(b.z, p.z)) {
                return false;
            }
        }
        over
    }
}

/// A support's strip over the whole joint, enclosed a stretch at a time (between two stations
/// next to each other, [`FootBlend::strip_cover`]), each once, when it is first asked for.
struct StripStretches {
    support: ProofSupport,
    leader: crate::blend::fillet_section::certificate::NurbsCurve,
    legs: [f64; 2],
    /// [`StripCover::widen`].
    widen: f64,
    /// The stations over the joint ([`FootBlend::check_stations`]).
    solved: Vec<FootStation>,
    /// Each stretch's enclosure, once made.
    covers: Vec<Option<StripCover>>,
    /// The stations and pieces made, against [`STRIP_COVER_PIECES`].
    made: usize,
}

/// `made`, with nothing for an error that is neither a cancel nor a defect.
fn unless_fault<T>(made: Result<Option<T>>) -> Result<Option<T>> {
    match made {
        Err(e) if !e.is_cancelled() && !e.is_defect() => Ok(None),
        made => made,
    }
}

/// The stations of an edge's piece's points in [`FootBlend::strip_off_face`]: `ts` holds
/// each point's one root of `g = (c − e)·e′` in the joint's piece `piece`, where `g_t` lies in
/// `gt` (one sign) and `|e′|` is at most `speed`.
#[derive(Clone, Copy)]
struct StripRoots {
    ts: Ivl,
    piece: [f64; 2],
    gt: Ivl,
    speed: f64,
}

impl StripRoots {
    /// The stations in the piece of the points within `pad` of the edge's: `g` moves by at
    /// most `pad |e′|` with the point, and `|g|` grows at least `|g_t|` per unit of `t` away
    /// from the roots, so no root lies farther than `pad |e′| / |g_t|` from `ts`, rounded
    /// outward, within the piece. `None` where that bound is not finite.
    fn widened(self, pad: f64) -> Option<Ivl> {
        let shift = pad * self.speed / self.gt.mig() * (1.0 + 8.0 * f64::EPSILON);
        if !(shift.is_finite() && shift >= 0.0) {
            return None;
        }
        let t = self.ts + Ivl::new(-shift, shift);
        let [a, b] = self.piece;
        Some(Ivl::new(t.lo.max(a), t.hi.min(b)))
    }
}

/// Which loops of a support's face [`FootBlend::strip_off_faces`] proves the strip clear of.
enum Rims {
    /// Every loop but the face's holes ([`hole_loops`]): the bead is built over a hole under its
    /// toe (#24180 W19 item 2).
    NotHoles,
    /// These holes only: whether a toe's strip lies over one ([`FootBlend::strips_over_holes`]).
    HolesOnly(Vec<LoopId>),
}

impl FootBlend {
    /// The faces of `target` a toe on `face` may run on onto past a split of it (an imprint, a
    /// seam, a plate of two faces: [`continuing_faces`]), their planes compared within the
    /// larger of the part's and the kernel's zone tolerance over the box round the leader's
    /// enclosure grown by the larger of `legs`. `target` is only read.
    ///
    /// # Errors
    ///
    /// Those of the enclosure, the topology and the comparison.
    fn onward(
        &self,
        k: &Kernel,
        target: &Brep,
        face: FaceId,
        legs: [f64; 2],
    ) -> Result<Vec<FaceId>> {
        use crate::blend::fillet_section::certificate::{curve_derivs_over, NurbsCurve};
        let joint = NurbsCurve::of(&self.leader)?;
        let along = Ivl::new(self.interval.min(), self.interval.max());
        let Some(c) = curve_derivs_over(&joint, along, 0, None)?.first().copied() else {
            return Ok(Vec::new());
        };
        let tol = crate::geom::tol::zone_tol3d(k, crate::geom::tol::USE_DEFAULT)
            .max(target.tolerance())
            .max(target.face(face)?.tolerance);
        let reach = reach_box(
            &[
                Point3::new(c.x.lo, c.y.lo, c.z.lo),
                Point3::new(c.x.hi, c.y.hi, c.z.hi),
            ],
            legs.into_iter().fold(0.0, f64::max) + tol,
        );
        continuing_faces(target, face, tol, &reach)
    }

    /// [`FootBlend::strip_off_faces`] on `face` alone, and where its strip runs off it or is not
    /// proved, again on `face` with the faces it runs on onto past a split ([`FootBlend::onward`]), where it
    /// has any: the edges between those faces are then inside the strip's face, not its
    /// boundary. A part with no split face is proved as before.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::strip_off_faces`] and [`FootBlend::onward`].
    fn strip_off_face(
        &self,
        k: &Kernel,
        i: usize,
        target: &mut Brep,
        face: FaceId,
        legs: StripLegs<'_>,
        within: &[[f64; 2]],
        rims: &Rims,
    ) -> Result<StripRead> {
        // a split's edge in the strip leaves it off the face or, where the proof stops at it,
        // unproved: either way it is tried again over the faces that continue the face
        let alone = self.strip_off_faces(k, i, target, face, &[], legs, within, rims)?;
        if alone.held() {
            return Ok(alone);
        }
        let onward = self.onward(k, target, face, legs.legs)?;
        if onward.is_empty() {
            return Ok(alone);
        }
        let onward = with_holes(k, target, &onward)?;
        self.strip_off_faces(k, i, target, face, &onward, legs, within, rims)
    }

    /// Whether the strip of support `i` at the leg `z`, from the root to the toe over the
    /// weld's spans `within` (leader parameters, ascending; none: the whole joint), lies on
    /// `face` of `target`, or on it and the faces `onward` that continue its surface past a
    /// split (one face, their shared edges inside it): it is **proved** to where nothing is read;
    /// every piece of the boundary proved in it is, every piece halved down to rounding or read on
    /// the band's edge to rounding ([`StripPair::Along`]), and where
    /// the proof stopped (past [`STRIP_PAIRS`] pairs) ([`StripRead`]).
    ///
    /// The band is the points `P` of the station planes `(P − e(t))·e′(t) = 0` with `t` over
    /// each span, less [`strip_margin`] (`η`, along the joint) from the span's ends (not at an
    /// end on a closed joint's seam where the spans meet across it, nor on a ring), and
    /// `|P − e(t)|` from `η` to `z − η`: the strip less a margin of the bead's fit tolerance
    /// at the root, at the toe and at the ends, where the face may end (the face's own edge on
    /// the root, its side at a square end) or the toe lie on its boundary. Against an edge
    /// whose own tolerance with the face's is more, the margin is that (an eighth of the
    /// leg at most): the boundary is known no closer. In a shaped end's zone `z` is the leg its law
    /// gives at `t` ([`StripLegs`]), enclosed over the stations of each pair, so the toe's line there
    /// is the one the bead's own toe follows, between any two stations too. Two parts:
    ///
    /// - one point of each span's band is on the face: the foot at half the leg at the span's
    ///   middle, classified on it (trims included);
    /// - no edge of the face's boundary (a seam, used twice by the face, is not its boundary;
    ///   an edge with no curve, a pole, neither) has a point in the band: each edge's
    ///   parameter and the joint's cut at their knots, each pair cleared
    ///   in intervals ([`crate::blend::fillet_section::certificate::curve_derivs_over_about`],
    ///   rounded outward), else halved. A pair is cleared where every point of the edge's
    ///   piece is farther than the leg from the joint's piece, or in no station plane of it
    ///   (`(c − e)·e′` keeps its sign), or the joint's piece is in an end's margin; else where
    ///   the station's parameter `t*(τ)` of each point `c(τ)` of the edge's piece is the only
    ///   root in the joint's piece (interval Newton on `g = (c − e)·e′`, `g_t = (c − e)·e″ −
    ///   |e′|²` of one sign, its image inside the piece) and, by the mean value form about the
    ///   piece's middle, `w = c(τ) − e(t*(τ))` with `w′ = c′ − e′ (c′·e′)/(|e′|² − w·e″)`, the
    ///   point is nearer the root than `η`, farther than `z − η`, or (a plane support, whose
    ///   strip is the ray along the side) on the side away from the face's, `w·s (n × e′) <
    ///   0`, or (a curved support) outside every box of the strip's enclosure over the
    ///   stations `t*` reaches, the edge's points widened by the edge's and the face's
    ///   tolerances, with at least one box over those stations ([`FootBlend::strip_cover`]: the
    ///   chains' boxes, every point of the strip from the root to the toe in one of them); or
    ///   `t*` is in an end's margin. The distance is read to second order as well
    ///   ([`station_distance`]), or a round rim right at the toe is halved some ten times finer.
    ///   Where the edge's stations are not shown inside the joint's piece, the piece whose
    ///   stations reach over more than half of the other is halved, so an edge cut where the
    ///   joint is (a rim, the far foot of a web, round the same axis) is decided after a few
    ///   halvings; a closed joint's pieces run on past its seam for that, along its own form.
    ///   On the joint's own edge (its curve the leader itself) a
    ///   pair is cleared too where the box of `e′` over the hull of its two pieces has a
    ///   positive product with `e′` over the joint's piece: `(e(τ) − e(t))·e′(t)` is then zero
    ///   at `τ = t` only, the root. Whatever that edge's tolerance, the root is on it. The edge's
    ///   points taken `pad` about
    ///   its curve have their stations within `t*`'s widened by `pad |e′| / |g_t|` (the mean
    ///   value form of `g` in `t`): the enclosure's boxes over those are asked.
    ///
    /// Each span's band's points on the strip are one connected piece (one point at each `t` and
    /// distance, [`FootBlend::prove_chain`]), on the face's surface: with no boundary in it and
    /// one point on the face, all of it is on the face. On a curved support whose strip is not
    /// enclosed (a piece's chain not proved, the cover past its budget, or its making refused),
    /// an edge of the face in the band but off the strip is refused too (a pair not cleared):
    /// conservative.
    ///
    /// # Errors
    ///
    /// A defect for a support that is not one; those of the topology, the evaluations and the
    /// enclosures.
    #[allow(clippy::too_many_arguments)]
    fn strip_off_faces(
        &self,
        k: &Kernel,
        i: usize,
        target: &mut Brep,
        face: FaceId,
        onward: &[(FaceId, Vec<LoopId>)],
        legs: StripLegs<'_>,
        within: &[[f64; 2]],
        rims: &Rims,
    ) -> Result<StripRead> {
        crate::profile::profile_scope!(k, "weld::foot::strip_off_face");
        use crate::blend::fillet_section::certificate::{
            curve_derivs_over_about, curve_derivs_over_centred, NurbsCurve,
        };
        use crate::blend::fillet_section::series::{v_add, v_scale, v_sub, V3};
        use crate::surface::surface::SurfaceKind;
        let z = legs.legs.get(i).copied().unwrap_or(0.0);
        let Some(side) = self.sides.get(i) else {
            return Err(defect(
                "a strip was asked of a support the foot blend does not have",
            ));
        };
        let eta = strip_margin(z);
        // the face's holes (#24180 W19 item 2): left out of the boundary proved, unless only
        // they are proved
        let face_holes = match rims {
            Rims::NotHoles => hole_loops(k, target, face)?,
            Rims::HolesOnly(_) => Vec::new(),
        };
        let (lo, hi) = (self.interval.min(), self.interval.max());
        let domain = side.surface.natural_uv_domain_with_nurb(k)?;
        let periods = periods_of(k, &side.surface, &domain)?;
        let spans: Vec<[f64; 2]> = if within.is_empty() {
            vec![[lo, hi]]
        } else {
            within.to_vec()
        };
        // one point of each span's band on the face: the foot at half the leg at its middle
        let mut read = StripRead::default();
        let mut root_uv = None;
        for &[a, b] in &spans {
            let middle = 0.5 * (a + b);
            let (root, tangent) = self.root_at(k, middle)?;
            match self.foot(k, i, root, tangent, 0.5 * legs.at(i, middle), None)? {
                Ok((p, uv, r)) => {
                    let uv = wrapped(&domain, periods, uv);
                    // over the holes' rims only, the strip's own point decides nothing
                    let only_holes = matches!(rims, Rims::HolesOnly(_));
                    if !only_holes
                        && !face_holds_except(k, target, face, uv, &face_holes)?
                        && !held_on_any(k, target, onward, p)?
                    {
                        read.anchor = read.anchor.or(Some(p));
                    }
                    root_uv = root_uv.or(Some(r));
                }
                Err(_) => read.anchor = read.anchor.or(Some(root)),
            }
        }
        let Some(root_uv) = root_uv else {
            // no span's point is made: nothing to read the strip from
            return if read.anchor.is_some() {
                Ok(read)
            } else {
                Err(defect("a strip was asked over no span"))
            };
        };
        // a plane support's side, `s (n × e′)` as `n` times the side: its strip is the ray
        // along it
        let across = match side.surface.kind() {
            SurfaceKind::Plane(_) => normal_at(k, &side.surface, root_uv)?
                .map(|n| n * side.side)
                .map(|n| V3 {
                    x: Ivl::from(n.x),
                    y: Ivl::from(n.y),
                    z: Ivl::from(n.z),
                }),
            _ => None,
        };
        let leader = NurbsCurve::of(&self.leader)?;
        let joint = form_over(k, leader.clone(), &self.curve, [lo, hi])?;
        let (joint_knots, _) = self.leader.knots(None)?;
        // each span's pieces, with the span
        let joint_pieces: Vec<([f64; 2], [f64; 2])> = spans
            .iter()
            .flat_map(|&[a, b]| {
                pieces_of(&joint_knots, a, b)
                    .into_iter()
                    .map(move |p| (p, [a, b]))
            })
            .collect();
        // the spans' ends' margins, in the joint's parameter: `η` over the joint's top speed,
        // enclosed about the joint itself: about the origin the bound on a rational joint grows
        // with its distance from there, the margins shrink by as much, and a boundary edge that
        // rises from the joint's end took pairs without end
        let speed = curve_derivs_over_centred(&joint, Ivl::new(lo, hi), 1, None)?
            .get(1)
            .map(|d| ivl_norm(*d))
            .ok_or_else(|| {
                defect("the leader's derivatives over its own interval came back without the first")
            })?;
        let margin_of = |eta: f64| {
            if speed.is_finite() && speed > 0.0 {
                eta / speed
            } else {
                0.0
            }
        };
        // none on a ring (the whole of a closed joint), nor at the seam where two spans meet
        // across it ([`FootBlend::meets_across_seam`])
        let ring =
            self.closed && spans.len() == 1 && spans.first().is_some_and(|&s| self.cuts(s).1);
        let seam = self.meets_across_seam(&spans);
        let gap = 1e-12 * (1.0 + lo.abs().max(hi.abs()));
        let margins = |eta: f64, [a, b]: [f64; 2]| -> [f64; 2] {
            let margin = margin_of(eta);
            if ring {
                return [0.0; 2];
            }
            [
                if seam && (a - lo).abs() <= gap {
                    0.0
                } else {
                    margin
                },
                if seam && (b - hi).abs() <= gap {
                    0.0
                } else {
                    margin
                },
            ]
        };
        (read.eta, read.margin) = (eta, margin_of(eta));
        // each joint's piece's box; and at a closed joint's seam the span its stations are sought
        // in run on past it, over as much again: an edge that starts at the seam's station has
        // them there on both sides. Only a station on the joint shows a point off the face
        let boxes = joint_pieces
            .iter()
            .map(|&([a, b], _)| point_over(&joint, a, b))
            .collect::<Result<Vec<_>>>()?;
        let joint_pieces: Vec<([f64; 2], [f64; 2])> = joint_pieces
            .into_iter()
            .map(|(p, [a, b])| {
                let past_start = ring || (seam && (a - lo).abs() <= gap);
                let past_end = ring || (seam && (b - hi).abs() <= gap);
                let more = b - a;
                let from = if past_start { a - more } else { a };
                (p, [from, if past_end { b + more } else { b }])
            })
            .collect();
        let in_margin = |eta: f64, t: Ivl, span: [f64; 2]| {
            let [ms, me] = margins(eta, span);
            (ms > 0.0 && t.hi <= span[0] + ms) || (me > 0.0 && t.lo >= span[1] - me)
        };
        // the boundary edges of the face and the faces it runs on onto, each with how many uses
        // it has in their loops: an edge between two of them has two, as a seam has
        let mut edges: Vec<(EdgeId, usize, EdgeuseId)> = Vec::new();
        let mut face_tolerance = crate::topology::face::p2::tolerance(target, face)?;
        for f in std::iter::once(face).chain(onward.iter().map(|&(f, _)| f)) {
            face_tolerance = face_tolerance.max(crate::topology::face::p2::tolerance(target, f)?);
            let left_out = match rims {
                Rims::NotHoles if f == face => face_holes.clone(),
                Rims::NotHoles => hole_loops(k, target, f)?,
                Rims::HolesOnly(_) => Vec::new(),
            };
            for l in crate::topology::face::p2::loops(target, f, false, None)? {
                match rims {
                    Rims::NotHoles if left_out.contains(&l) => continue,
                    Rims::HolesOnly(only) if !only.contains(&l) => continue,
                    _ => {}
                }
                for eu in crate::topology::loopuse::loop_edgeuses(target, l)? {
                    let Some(e) = eu1::edge(target, eu)? else {
                        continue;
                    };
                    match edges.iter_mut().find(|(g, ..)| *g == e) {
                        Some((_, uses, _)) => *uses += 1,
                        None => edges.push((e, 1, eu)),
                    }
                }
            }
        }
        // a curved support's strip enclosed, each stretch made the first time a pair needs it
        // ([`FootBlend::strip_clears`]); a cover refused for a reason not the kernel's
        // fault is not made (no pair is then cleared by it), a defect or a cancel is reported
        let cover: std::cell::RefCell<Option<Option<StripStretches>>> =
            std::cell::RefCell::new(None);
        // whether the edge's points `p`, each within `pad` of the edge's curve, lie outside
        // the strip's enclosure over the stations they have ([`StripCover::clears`]; `roots`
        // the stations of `p` themselves, [`StripRoots`])
        let outside_strip = |p: V3<Ivl>, roots: StripRoots, pad: f64| -> Result<bool> {
            let mut slot = cover.borrow_mut();
            if slot.is_none() {
                // (at the whole legs, which hold the strip of the lesser ones)
                *slot = Some(unless_fault(self.strip_stretches(k, i, legs.legs))?);
            }
            let Some(Some(strip)) = slot.as_mut() else {
                return Ok(false);
            };
            // the stations of the points within the pad and the form's distance of `p`
            let Some(ts) = roots.widened(pad + strip.widen) else {
                return Ok(false);
            };
            let clear = unless_fault(self.strip_clears(k, i, strip, p, ts, pad))?;
            if clear.is_none() {
                *slot = Some(None);
            }
            Ok(clear == Some(true))
        };
        // [`StripRead::loose`]: read only of a strip not held, so the rest is enclosed only then
        let loose = |held: bool| -> Result<bool> {
            Ok(match cover.borrow_mut().as_mut() {
                None => false,
                Some(None) => true,
                Some(Some(strip)) => {
                    !held && unless_fault(self.strip_whole(k, i, strip))?.is_none()
                }
            })
        };
        let mut pairs = 0_usize;
        for (e, uses, eu) in edges {
            // a seam: the face on both sides of it
            if uses > 1 {
                continue;
            }
            let Some(curve) = edge::curve(target, e)? else {
                continue;
            };
            let form = leader_of(curve)?;
            let whole = NurbsCurve::of(&form)?;
            let (knots, _) = form.knots(None)?;
            let range = edge::interval(target, e)?;
            // the joint's own edge: its curve the leader itself, its points the root's
            let on_joint = whole == leader;
            let cn = form_over(k, whole, curve, [range.min(), range.max()])?;
            // the edge is on the face's surface only to the edge's and the face's tolerances:
            // its points are taken that far about its curve against the strip's enclosure
            let pad = edge::tolerance(target, e)? + face_tolerance;
            // the edge is known no closer than that: its own margin, where that is more
            let eta = eta.max(pad.min(0.125 * z));
            // of a pair to halve, whether it is the edge's piece, where its stations say so; of a
            // pair in the band, its stations
            let halve_edge = std::cell::Cell::new(None::<bool>);
            let seen = std::cell::Cell::new(Ivl::new(lo, hi));
            // one pair of an edge's piece and a joint's piece
            let pair = |ep: [f64; 2], jp: [f64; 2], span: [f64; 2]| -> Result<StripPair> {
                let [ta, tb] = jp;
                let [ua, ub] = ep;
                // the joint's own edge: a point `e(τ)` is in the station plane of `t` where
                // `g = (e(τ) − e(t))·e′(t) = 0`, and `g = (τ − t) m·e′(t)` with `m` the mean of
                // `e′` between `t` and `τ`, inside the box of `e′` over the hull of the two
                // pieces. Where that box's product with `e′` over the joint's piece is
                // positive, `g` is zero only at `τ = t`, where the point is the root itself
                // (`|w| = 0 < η`), so no point of the pair is in the band. Without it the pairs
                // along the diagonal `τ ≈ t` were halved until `|w|` fell under `η`: some 30000
                // pairs of a bead round a rod, against at most a few hundred for any other edge
                if on_joint {
                    let hull = Ivl::new(ua.min(ta), ub.max(tb));
                    let over_hull = curve_derivs_over_centred(&joint, hull, 1, None)?;
                    let over_piece = curve_derivs_over_centred(&joint, Ivl::new(ta, tb), 1, None)?;
                    if let (Some(&m), Some(&d)) = (over_hull.get(1), over_piece.get(1)) {
                        if joint_pair_clears(m, d) {
                            return Ok(StripPair::Clear);
                        }
                    }
                }
                halve_edge.set(None);
                let um = 0.5 * (ua + ub);
                let o = curve.evaluate_point(k, um)?;
                let about = [o.x, o.y, o.z];
                let over = curve_derivs_over_about(&cn, Ivl::new(ua, ub), 1, None, about)?;
                let along = curve_over(&joint, Ivl::new(ta, tb), 1, about)?;
                let (Some(&c), Some(&c1), Some(&j), Some(&d)) =
                    (over.first(), over.get(1), along.first(), along.get(1))
                else {
                    return Err(defect(
                        "a curve's derivatives over a piece of its own range came back short",
                    ));
                };
                let w = v_sub(c, j);
                let past = ivl_least(w) > legs.over(i, Ivl::new(ta, tb)).hi - eta;
                if past || ivl_norm(w) < eta || in_margin(eta, Ivl::new(ta, tb), span) {
                    return Ok(StripPair::Clear);
                }
                let g = idot(w, d);
                if g.lo > 0.0 || g.hi < 0.0 {
                    return Ok(StripPair::Clear);
                }
                let one_sign = |x: Ivl| x.lo > 0.0 || x.hi < 0.0;
                // interval Newton on g in t about the joint's piece's middle, for every τ: on
                // the piece, then on it widened by half on each side (within the span: a
                // station outside it is not in its band), for a root next to the piece's end;
                // the roots in the wider piece hold those in it. Last by its whole width: an edge
                // beside the joint with the joint's own ends is cut where the joint is, and its
                // piece from such a cut, halved in turn with the joint's, stays between a half
                // and the whole of it long, so half the width never holds its stations
                let width = tb - ta;
                let beside = |share: f64| {
                    [
                        (ta - share * width).max(span[0]),
                        (tb + share * width).min(span[1]),
                    ]
                };
                let mut found = None;
                // the roots in the piece where the image did not fit inside it (all of them
                // in it, unproved one per point)
                let mut stations = None;
                for (nth, [sa, sb]) in [jp, beside(0.5), beside(1.0)].into_iter().enumerate() {
                    let over_t = curve_over(&joint, Ivl::new(sa, sb), 2, about)?;
                    let (Some(&js), Some(&ds), Some(&dds)) =
                        (over_t.first(), over_t.get(1), over_t.get(2))
                    else {
                        return Err(defect(
                            "the leader's derivatives over a piece of its own interval came back short",
                        ));
                    };
                    let gt = idot(v_sub(c, js), dds) - idot(ds, ds);
                    if !one_sign(gt) {
                        continue;
                    }
                    let speed = ivl_norm(ds);
                    let sm = 0.5 * (sa + sb);
                    let at = curve_derivs_over_about(&joint, Ivl::from(sm), 1, None, about)?;
                    let (Some(&jm), Some(&dm)) = (at.first(), at.get(1)) else {
                        return Err(defect(
                            "the leader's derivatives at a parameter of its own interval came back short",
                        ));
                    };
                    let off = idot(v_sub(c, jm), dm);
                    let n = Ivl::from(sm) - off / gt;
                    if halve_edge.get().is_none() {
                        halve_edge.set(Some((off.hi - off.lo) / gt.mig() >= 0.5 * (tb - ta)));
                    }
                    let ts = Ivl::new(n.lo.max(sa), n.hi.min(sb));
                    // no root in the piece, or all of them in an end's margin
                    let none = ts.lo > ts.hi || ts.lo.is_nan() || ts.hi.is_nan();
                    if none || in_margin(eta, ts, span) {
                        return Ok(StripPair::Clear);
                    }
                    // (the widest piece's roots are the loosest: the strip's enclosure is asked
                    // over the ones before)
                    if nth < 2 {
                        stations = Some(StripRoots {
                            ts,
                            piece: [sa, sb],
                            gt,
                            speed,
                        });
                    }
                    // a root for every τ of the piece, the only one: the image inside it
                    if n.lo > sa && n.hi < sb {
                        found = Some((nth, sm, gt, jm, dm, ts));
                        break;
                    }
                }
                // the edge's points as they are, the strip's enclosure's frame
                let [ax, ay, az] = about;
                let at = V3 {
                    x: Ivl::from(ax),
                    y: Ivl::from(ay),
                    z: Ivl::from(az),
                };
                let Some((nth, tm, gt, jm, dm, ts)) = found else {
                    // where the roots are not proved one per point (a root at the piece's end,
                    // as at a closed joint's seam), the edge's points may still lie outside the
                    // strip's enclosure over every station they can have
                    if let (true, Some(roots)) = (across.is_none(), stations) {
                        if outside_strip(v_add(c, at), roots, pad)? {
                            return Ok(StripPair::Clear);
                        }
                    }
                    return Ok(StripPair::Split);
                };
                // from here on the longer piece is halved
                halve_edge.set(None);
                // at the roots: w about the edge's piece's middle, its rate along the edge
                let mid = curve_derivs_over_about(&cn, Ivl::from(um), 1, None, about)?;
                let (Some(&cm), Some(&c1m)) = (mid.first(), mid.get(1)) else {
                    return Err(defect(
                        "a curve's point at a parameter of its own range came back short",
                    ));
                };
                let nm = Ivl::from(tm) - idot(v_sub(cm, jm), dm) / gt;
                let tsm = Ivl::new(nm.lo.max(ts.lo), nm.hi.min(ts.hi));
                if tsm.lo > tsm.hi || tsm.lo.is_nan() || tsm.hi.is_nan() {
                    return Err(defect(
                        "interval Newton lost the root at the piece's middle, which every point of the piece has",
                    ));
                }
                let at_root = curve_derivs_over_about(&joint, tsm, 0, None, about)?;
                let roots = curve_over(&joint, ts, 2, about)?;
                let (Some(&jr), Some(&js), Some(&ds), Some(&dds)) =
                    (at_root.first(), roots.first(), roots.get(1), roots.get(2))
                else {
                    return Err(defect(
                        "the leader's derivatives over a piece of its own interval came back short",
                    ));
                };
                let gts = idot(v_sub(c, js), dds) - idot(ds, ds);
                if !one_sign(gts) {
                    return Ok(StripPair::Split);
                }
                let rate = idot(c1, ds) / (Ivl::from(0.0) - gts);
                let wc = v_add(
                    v_sub(cm, jr),
                    v_scale(
                        v_sub(c1, v_scale(ds, rate)),
                        Ivl::new(ua, ub) - Ivl::from(um),
                    ),
                );
                let (mut least, mut most) = (ivl_least(wc), ivl_norm(wc));
                // the toe's own distance over the stations, less the margin
                let toe = legs.over(i, ts);
                let toe = [toe.lo - eta, toe.hi - eta];
                if most >= eta && least <= toe[1] && (least <= eta || most >= toe[0]) {
                    // on the band's edge: read closer
                    let edge_over = curve_derivs_over_about(&cn, Ivl::new(ua, ub), 2, None, about)?;
                    if let Some(&c2) = edge_over.get(2) {
                        let h = Ivl::new(ua, ub) - Ivl::from(um);
                        let [near, far] =
                            station_distance([v_sub(cm, jr), wc], [c1m, c1, c2], [ds, dds], h);
                        (least, most) = (least.max(near), most.min(far));
                    }
                }
                if most < eta || least > toe[1] {
                    return Ok(StripPair::Clear);
                }
                let sigma = across.map(|n| idot(wc, icross(n, ds)));
                if sigma.is_some_and(|s| s.hi < 0.0) {
                    return Ok(StripPair::Clear);
                }
                // a curved support: the edge's points outside the strip's enclosure at their
                // stations are not on it (on the other side of the root, or another sheet)
                if let (true, Some(roots)) = (across.is_none(), stations) {
                    if outside_strip(v_add(c, at), roots, pad)? {
                        return Ok(StripPair::Clear);
                    }
                }
                let [ms, me] = margins(eta, span);
                let inside =
                    (ms <= 0.0 || ts.lo > span[0] + ms) && (me <= 0.0 || ts.hi < span[1] - me);
                // past a closed joint's seam its form runs on, which need not be the joint
                let inside = inside && ts.lo >= lo && ts.hi <= hi;
                seen.set(ts);
                // (on a curved support, in the band but not shown off the strip, only halving
                // decides a pair found in the widest piece alone)
                let decided = nth < 2 || across.is_some();
                if decided
                    && least > eta
                    && most < toe[0]
                    && inside
                    && sigma.is_none_or(|s| s.lo > 0.0)
                {
                    return Ok(StripPair::Off);
                }
                // on the band's edge to a ten-millionth of the margin all along the piece: an edge
                // that lies along the band's edge is so at every length, and halved to rounding it
                // took every pair of the limit
                let width = most - least + (toe[1] - toe[0]);
                if inside && sigma.is_some_and(|s| s.lo > 0.0) && width <= 1e-7 * eta {
                    return Ok(StripPair::Along);
                }
                Ok(StripPair::Split)
            };
            for span in pieces_of(&knots, range.min(), range.max()) {
                k.check_cancelled(OP)?;
                // only the joint's pieces the edge's comes within the leg of, by their boxes: an
                // edge far off costs no pair
                let far = point_over(&cn, span[0], span[1])?;
                let mut work: Vec<([f64; 2], [f64; 2], [f64; 2])> = joint_pieces
                    .iter()
                    .zip(&boxes)
                    .filter(|&(_, &near)| ivl_least(v_sub(far, near)) <= z - eta)
                    .map(|(&(jp, whole), _)| (span, jp, whole))
                    .collect();
                if !work.is_empty() {
                    read.eta = read.eta.max(eta);
                    read.margin = read.margin.max(margin_of(eta));
                }
                while let Some((ep, jp, whole)) = work.pop() {
                    k.check_cancelled(OP)?;
                    pairs += 1;
                    let [ua, ub] = ep;
                    let [ta, tb] = jp;
                    let here = || curve.evaluate_point(k, 0.5 * (ua + ub));
                    if pairs > STRIP_PAIRS {
                        read.stopped = Some(here()?);
                        read.loose = loose(read.held())?;
                        return Ok(read);
                    }
                    match pair(ep, jp, whole)? {
                        StripPair::Clear => {}
                        found @ (StripPair::Off | StripPair::Along) => read.hits.push(StripHit {
                            ts: seen.get(),
                            at: here()?,
                            proved: matches!(found, StripPair::Off),
                            rim: Some(eu),
                        }),
                        StripPair::Split => {
                            // the piece its stations name, else the longer, halved; pieces down to
                            // rounding are not proved
                            // each piece's size by the polygon through its ends and middle (a
                            // closed piece's chord is nothing)
                            let size = |c: &Curve, a: f64, b: f64| -> Result<f64> {
                                let (p, m, q) = (
                                    c.evaluate_point(k, a)?,
                                    c.evaluate_point(k, 0.5 * (a + b))?,
                                    c.evaluate_point(k, b)?,
                                );
                                Ok(p.distance(m) + m.distance(q))
                            };
                            let by_edge = match halve_edge.get() {
                                Some(by_edge) => by_edge,
                                None => size(curve, ua, ub)? >= size(&self.curve, ta, tb)?,
                            };
                            let [a, b] = if by_edge { ep } else { jp };
                            if b - a <= 1e-12 * (1.0 + a.abs().max(b.abs())) {
                                read.hits.push(StripHit {
                                    ts: Ivl::new(ta, tb),
                                    at: here()?,
                                    proved: false,
                                    rim: Some(eu),
                                });
                                continue;
                            }
                            let m = 0.5 * (a + b);
                            if by_edge {
                                work.push(([ua, m], jp, whole));
                                work.push(([m, ub], jp, whole));
                            } else {
                                work.push((ep, [ta, m], whole));
                                work.push((ep, [m, tb], whole));
                            }
                        }
                    }
                }
            }
        }
        read.loose = loose(read.held())?;
        Ok(read)
    }

    /// Support `i`'s strip at the legs `legs` over the whole joint, no stretch enclosed yet: the
    /// stations over the joint ([`FootBlend::check_stations`]). `None` where the support has no
    /// NURBS form, the leg is not positive and finite, a station is not made, or the stations
    /// pass [`STRIP_COVER_PIECES`]: the strip is then not enclosed (and no point is cleared by it).
    ///
    /// # Errors
    ///
    /// Those of the stations and the evaluations.
    fn strip_stretches(
        &self,
        k: &Kernel,
        i: usize,
        legs: [f64; 2],
    ) -> Result<Option<StripStretches>> {
        use crate::blend::fillet_section::certificate::NurbsCurve;
        let (Some(side), Some(&z)) = (self.sides.get(i), legs.get(i)) else {
            return Ok(None);
        };
        if !(z.is_finite() && z > 0.0) {
            return Ok(None);
        }
        let Some(support) = ProofSupport::of(k, &side.surface)? else {
            return Ok(None);
        };
        // the form's distance from the support (`StripCover::widen`)
        let widen = match side.surface.kind_with_nurb(k)? {
            crate::surface::surface::SurfaceKind::ProceduralBlend(pb) => pb.bound(),
            _ => 0.0,
        };
        let leader = NurbsCurve::of(&self.leader)?;
        // the stations and pieces made, against the budget
        let mut made = 0_usize;
        let mut solved: Vec<FootStation> = Vec::new();
        for t in self.check_stations(&[])? {
            made += 1;
            if made > STRIP_COVER_PIECES {
                return Ok(None);
            }
            match self.try_station(k, t, legs, solved.last())? {
                Ok(s) => solved.push(s),
                Err(_) => return Ok(None),
            }
        }
        Ok(Some(StripStretches {
            support,
            leader,
            legs,
            widen,
            covers: solved.windows(2).map(|_| None).collect(),
            solved,
            made,
        }))
    }

    /// Whether the points `p` lie outside support `i`'s strip over the stations `ts`
    /// ([`StripCover::clears`]): the stretches over `ts` are enclosed one by one, and the first
    /// that does not clear `p` answers no. Yes only once every stretch of the joint is enclosed
    /// ([`FootBlend::strip_whole`]). `None` where one asked for is not.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::strip_cover`].
    fn strip_clears(
        &self,
        k: &Kernel,
        i: usize,
        strip: &mut StripStretches,
        p: crate::blend::fillet_section::series::V3<Ivl>,
        ts: Ivl,
        pad: f64,
    ) -> Result<Option<bool>> {
        let mut over = false;
        for j in 0..strip.covers.len() {
            let Some(&[a, b]) = strip.solved.get(j..j + 2) else {
                return Ok(None);
            };
            if a.t > ts.hi || ts.lo > b.t {
                continue;
            }
            over = true;
            let Some(cover) = self.strip_cover(k, i, strip, j)? else {
                return Ok(None);
            };
            if !cover.clears(p, ts, pad) {
                return Ok(Some(false));
            }
        }
        // (a gap clears nothing)
        if !over {
            return Ok(Some(false));
        }
        Ok(self.strip_whole(k, i, strip)?.map(|()| true))
    }

    /// Every stretch of support `i`'s strip enclosed; `None` where one is not.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::strip_cover`].
    fn strip_whole(&self, k: &Kernel, i: usize, strip: &mut StripStretches) -> Result<Option<()>> {
        for j in 0..strip.covers.len() {
            if self.strip_cover(k, i, strip, j)?.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(()))
    }

    /// Stretch `j` of support `i`'s strip, enclosed ([`StripCover`]) the first time it is asked
    /// for: cut and halved as [`FootBlend::prove_feet`] cuts it, and over each piece the foot
    /// proved ([`FootBlend::prove_piece`]) and the chain from the root to it
    /// ([`FootBlend::prove_chain`]), its boxes kept. `None` where a station is not made, a piece
    /// stays unproved, or the strip's pieces pass [`STRIP_COVER_PIECES`]: the strip is then not
    /// enclosed (and no point is cleared by it).
    ///
    /// # Errors
    ///
    /// Those of the stations, the evaluations and the enclosures.
    fn strip_cover<'a>(
        &self,
        k: &Kernel,
        i: usize,
        strip: &'a mut StripStretches,
        j: usize,
    ) -> Result<Option<&'a StripCover>> {
        if strip.covers.get(j).is_some_and(Option::is_none) {
            let legs = strip.legs;
            let (Some(&z), Some(&[a, b])) = (legs.get(i), strip.solved.get(j..j + 2)) else {
                return Ok(None);
            };
            let reach = z * PIECE_OF_LEG;
            let mut work: Vec<(FootStation, FootStation, usize)> = Vec::new();
            let count = (a.root.distance(b.root) / reach)
                .ceil()
                .clamp(1.0, MAX_PIECES) as usize;
            let mut from = a;
            for n in 1..=count {
                strip.made += 1;
                if strip.made > STRIP_COVER_PIECES {
                    return Ok(None);
                }
                let to = if n == count {
                    b
                } else {
                    let t = a.t + (b.t - a.t) * n as f64 / count as f64;
                    match self.try_station(k, t, legs, Some(&from))? {
                        Ok(s) => s,
                        Err(_) => return Ok(None),
                    }
                };
                work.push((from, to, 0));
                from = to;
            }
            work.reverse();
            let mut cover = StripCover {
                boxes: Vec::new(),
                widen: strip.widen,
            };
            let mut guess: Option<Point2> = None;
            while let Some((a, b, depth)) = work.pop() {
                strip.made += 1;
                if strip.made > STRIP_COVER_PIECES {
                    return Ok(None);
                }
                let (Some(&fa), Some(&fb)) = (a.feet.get(i), b.feet.get(i)) else {
                    return Ok(None);
                };
                if depth > 0 {
                    guess = None;
                }
                let (support, leader) = (&strip.support, &strip.leader);
                let leg = Ivl::from(z);
                let foot =
                    Self::prove_piece(k, support, leader, a.t, b.t, leg, fa, fb, &mut guess)?;
                let chained = match foot {
                    Some((.., path)) => self
                        .prove_chain(k, support, leader, i, &a, &b, z, path, Some(&mut cover))?
                        .is_some(),
                    None => false,
                };
                if chained {
                    continue;
                }
                if depth >= PROOF_HALVINGS {
                    return Ok(None);
                }
                let m = 0.5 * (a.t + b.t);
                let Ok(mid) = self.try_station(k, m, legs, Some(&a))? else {
                    return Ok(None);
                };
                work.push((mid, b, depth + 1));
                work.push((a, mid, depth + 1));
            }
            if let Some(slot) = strip.covers.get_mut(j) {
                *slot = Some(cover);
            }
        }
        Ok(strip.covers.get(j).and_then(Option::as_ref))
    }

    /// Where the strips from the root to the toes at the legs `legs`, over the spans `within`
    /// (none: the whole joint), are not proved on their faces of `target`, the one part both faces
    /// are of: one point of the face's boundary for each place along the joint, the first support's
    /// first; and last a `None` where part of a strip is not known, as the proof stopped at its
    /// limit ([`STRIP_PAIRS`] pairs a face), failed, or had no enclosure of a curved support's
    /// strip to place a piece by. None of either where both strips are proved.
    /// [`FootBlend::toes_on_faces`] reads the toes at its stations only and the bead is built on
    /// them: this says what they leave open, and never refuses. The legs, the spans and their ends
    /// are those a bead was built with: the strip asked is the full legs' up to each square end, and
    /// under its leg law in a shaped end's zone (a flat bead's, [`FootBlend::toe_laws`]). A piece of
    /// the boundary where `excused` holds is no matter: the bead is cut away there. `target` is
    /// left as it came in.
    ///
    /// # Errors
    ///
    /// A cancelled proof. One that fails otherwise has proved nothing: told with no place, so that
    /// no bead that builds is lost to the question.
    pub fn strip_unproved_on(
        &self,
        k: &Kernel,
        target: &mut Brep,
        legs: [f64; 2],
        within: &[[f64; 2]],
        ends: [BeadEnd; 2],
        excused: &dyn Fn(Point3) -> bool,
    ) -> Result<Vec<Option<Point3>>> {
        let laws = match self.toe_laws(k, legs, within, ends) {
            Ok(laws) => laws,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(vec![None]),
        };
        let legs = StripLegs { legs, laws: &laws };
        let (mut places, mut unknown) = (Vec::new(), false);
        for (i, side) in self.sides.iter().enumerate() {
            let Some(face) = side.face else {
                continue;
            };
            match self.strip_off_face(k, i, target, face, legs, within, &Rims::NotHoles) {
                Ok(mut strip) => {
                    strip.hits.retain(|hit| !excused(hit.at));
                    let loose = strip.loose && !strip.held();
                    unknown |= strip.stopped.is_some() || loose;
                    if !loose {
                        places.extend(strip.places(self.ring()).into_iter().map(Some));
                    }
                }
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => unknown = true,
            }
        }
        places.extend(unknown.then_some(None));
        Ok(places)
    }

    /// The leader's interval, where the joint closes on itself.
    fn ring(&self) -> Option<[f64; 2]> {
        self.closed
            .then(|| [self.interval.min(), self.interval.max()])
    }

    /// The refusal of support `i`'s strip as not proved at `at`
    /// ([`crate::error::blend::WeldGap::StripNotProved`]): no face named where the faces are of
    /// two bodies (a face id does not say whose).
    fn strip_not_proved(&self, i: usize, at: Point3) -> SolidError {
        let face = self
            .sides
            .get(i)
            .and_then(|side| side.face)
            .filter(|_| !self.bodies)
            .map(crate::error::TargetFace::of_target);
        Failure::new(
            OP,
            BlendFailure::WeldNotBuilt(crate::error::blend::WeldGap::StripNotProved),
        )
        .or_at(Site {
            edge: self.edge.map(TargetEdge::of_target),
            face,
            at: Some(at),
            ..Site::default()
        })
        .into_error()
    }
}

/// Whether `uv` lies on the rim of `domain` (to a millionth of its size): where a Newton the
/// surface's evaluation holds inside its domain stops when the point it seeks is past it.
/// Held there, the parameter is the rim's to rounding (about 1e-16 of the domain's size); a
/// millionth is far above that and far below any leg's share of a support, and a foot read as
/// on the rim is refused (no toe at the leg), never built: the margin errs to the refusal.
/// Chosen, not derived.
fn on_rim(domain: &Extent2d, periods: [Option<f64>; 2], uv: Point2) -> bool {
    let (lo, hi) = (domain.min(), domain.max());
    let rim = |x: f64, lo: f64, hi: f64, period: Option<f64>| {
        // a periodic direction has no rim: its seam is not where the face ends
        if period.is_some() {
            return false;
        }
        let d = 1e-6 * (hi - lo);
        (x - lo).abs() <= d || (x - hi).abs() <= d || x < lo || x > hi
    };
    let [pu, pv] = periods;
    rim(uv.x, lo.x, hi.x, pu) || rim(uv.y, lo.y, hi.y, pv)
}

/// The period of `surface` in u and in v over its natural domain `domain`, where it is
/// periodic.
///
/// # Errors
///
/// Those of the periodicity test.
fn periods_of(k: &Kernel, surface: &Surface, domain: &Extent2d) -> Result<[Option<f64>; 2]> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    let (lo, hi) = (domain.min(), domain.max());
    Ok([
        surface
            .is_periodic(k, domain, SurfParamType::U)?
            .then_some(hi.x - lo.x),
        surface
            .is_periodic(k, domain, SurfParamType::V)?
            .then_some(hi.y - lo.y),
    ])
}

/// `uv` with each periodic direction's parameter moved by whole periods into `domain`.
fn wrapped(domain: &Extent2d, periods: [Option<f64>; 2], uv: Point2) -> Point2 {
    let (lo, _) = (domain.min(), domain.max());
    let wrap = |x: f64, from: f64, period: Option<f64>| match period {
        Some(p) if p > 0.0 && p.is_finite() => from + (x - from).rem_euclid(p),
        _ => x,
    };
    let [pu, pv] = periods;
    Point2::new(wrap(uv.x, lo.x, pu), wrap(uv.y, lo.y, pv))
}

/// The weld's legs `legs` at the leader's parameter `t` under the zones `laws`
/// ([`FootBlend::toe_laws`]): the zone's law where `t` is in one, else the legs themselves.
fn law_at(laws: &[(f64, f64, Option<FootRamp>)], legs: [f64; 2], t: f64) -> LegLaw {
    let ramp = laws
        .iter()
        .find(|&&(a, b, _)| a.min(b) <= t && t <= a.max(b))
        .and_then(|&(_, _, ramp)| ramp);
    LegLaw { legs, ramp }
}

/// Legs finite and positive.
fn check_legs(legs: [f64; 2]) -> Result<()> {
    if legs.iter().all(|z| z.is_finite() && *z > 0.0) {
        Ok(())
    } else {
        Err(SolidError::invalid_input(OP, "a leg that is not positive"))
    }
}

/// The foot on `surface` in the plane through `root` square to the unit `tangent`, at
/// distance `z` from `root`, on the branch along the unit direction `b` (square to `tangent`,
/// into the face): Newton on `F1 = (P - root) . tangent`, `F2 = |P - root|^2 - z^2` in the
/// surface's parameters, from `uv`. A step out of `domain` across a periodic direction's seam
/// is moved back into it by whole periods ([`wrapped`]; the periods are read only then): the
/// surface holds its parameters to its domain, so a foot just past the seam would otherwise
/// be evaluated at the seam at every step and never met (#24180 W80).
///
/// # Errors
///
/// Those of the evaluations and of the periodicity test.
#[allow(clippy::too_many_arguments)]
fn newton(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    root: Point3,
    tangent: Vec3,
    b: Vec3,
    z: f64,
    uv: Point2,
    tol: f64,
) -> Result<Newton> {
    let mut uv = uv;
    let mut residual = f64::INFINITY;
    let mut step = f64::INFINITY;
    let mut periods: Option<[Option<f64>; 2]> = None;
    for _ in 0..NEWTON_STEPS {
        let d = surface.evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
        let (Some(&p), Some(&du), Some(&dv)) = (
            d.first().and_then(|r| r.first()),
            d.get(1).and_then(|r| r.first()),
            d.first().and_then(|r| r.get(1)),
        ) else {
            return Ok(Newton::Singular);
        };
        let w = p - root;
        let f1 = w.dot(tangent);
        let f2 = w.dot(w) - z * z;
        residual = f1.abs().max(f2.abs() / z.max(f64::MIN_POSITIVE));
        if f1.abs() <= tol && f2.abs() <= tol * z {
            if w.dot(b) <= 0.0 {
                return Ok(Newton::WrongSide);
            }
            return Ok(Newton::Found(p, uv));
        }
        let (a11, a12) = (du.dot(tangent), dv.dot(tangent));
        let (a21, a22) = (2.0 * w.dot(du), 2.0 * w.dot(dv));
        let det = a11 * a22 - a12 * a21;
        if det.abs() <= f64::EPSILON * (a11.abs() + a12.abs()) * (a21.abs() + a22.abs()) {
            return Ok(Newton::Singular);
        }
        let su = (f1 * a22 - f2 * a12) / det;
        let sv = (a11 * f2 - a21 * f1) / det;
        step = det::hypot(su, sv);
        uv = Point2::new(uv.x - su, uv.y - sv);
        let (lo, hi) = (domain.min(), domain.max());
        if uv.x < lo.x || uv.x > hi.x || uv.y < lo.y || uv.y > hi.y {
            let periods = match periods {
                Some(p) => p,
                None => *periods.insert(periods_of(k, surface, domain)?),
            };
            uv = wrapped(domain, periods, uv);
        }
    }
    Ok(Newton::NotConverged { residual, step, uv })
}

/// The fit tolerance a weld bead's section face is built to: 0.01 mm, far below what a weld
/// can be made or measured to. It is checked at samples (the midpoints between stations,
/// [`FootBlend::section_face`]), not proved: a sampled check, not a bound, until the face's
/// certificate follows. The feet themselves are solved to rounding at their stations
/// (Newton converges quadratically, so that costs a step or two); this tolerance sets how
/// many stations the face between them needs, which is where the time goes.
pub const WELD_FIT_TOLERANCE: f64 = 0.01;

/// How far a foot blend's root may lie off a support and still have a foot taken at the edge
/// of the support's domain ([`rim_foot`]): a micrometre, far below what a weld is made or
/// measured to and far above the rounding a part's edge keeps on its faces when the part is
/// moved. Chosen, not derived.
const FOOT_ROOT_GAP: f64 = 1e-6;

/// What [`rim_foot`] reads of a foot's solve: the support's domain, the root (and its
/// parameters on the support), the station's tangent, the direction into the face, the leg
/// and the solve's tolerance.
struct RimEdge<'a> {
    domain: &'a Extent2d,
    root: Point3,
    root_uv: Point2,
    tangent: Vec3,
    b: Vec3,
    z: f64,
    tol: f64,
}

/// The foot at `uv`, where a solve stopped on the edge of the support's domain, where the
/// foot lies past that edge by no more than the root lies off the support: a part moved or
/// made in other coordinates holds its edge on its faces to its rounding, not exactly, so the
/// root at an end of the edge can lie past the face's end by that much, and its foot with it.
///
/// The point returned is the support's point at `uv` held to the domain. It is not judged by
/// how nearly it meets the foot's equations but by how far it is from the foot they name,
/// and that distance is enclosed, not estimated: the foot is proved on the support's NURBS
/// form `support` (whose end pieces go on past the domain, where this foot lies) by
/// Krawczyk's test about the point's place on the form, which holds the equations' only
/// foot near the point in a box; the form is enclosed over that box and the distance is the
/// largest from the point to that enclosure, rounding included. The point is the foot only
/// where the root is off the support by at most [`FOOT_ROOT_GAP`], that distance is at most
/// twice the root's gap plus the solve's tolerance (the gap moves the foot by as much; the
/// factor is the margin for the two not being parallel) plus the enclosure's own spread (the
/// form's rounding, a few nanometres on a plane's wide net), that distance is at most
/// `2 FOOT_ROOT_GAP + tol`, and the point lies on the face's side. So a foot taken here on a
/// proof is within `2 FOOT_ROOT_GAP + tol` of the equations' foot, a bound a caller can rely
/// on ([`FootStation::feet`]); a foot whose proved enclosure is further off, and a foot further
/// past the edge, are no toe, as before. Where the proof cannot decide (a support with no
/// NURBS form, or whose form is only a net near it ([`form_is_the_surface`]), a point not
/// placed on the form, no box held by the test, or the box not enclosed), the foot is judged
/// by its Newton correction, as before the proof ([`rim_foot_estimated`]), so a weld that
/// built before still builds. Inside the domain the feet stay solved to rounding:
/// this reads only the edge.
///
/// # Errors
///
/// Those of the evaluations and the enclosures.
fn rim_foot(
    k: &Kernel,
    surface: &Surface,
    support: Option<&ProofSupport>,
    edge: &RimEdge<'_>,
    uv: Point2,
) -> Result<Option<(Point3, Point2)>> {
    use crate::blend::fillet_section::series::V3;
    let Some(on) = surface
        .evaluate(k, edge.root_uv, 0, 0, EvaluateFlags::default())?
        .first()
        .and_then(|r| r.first())
        .copied()
    else {
        return Ok(None);
    };
    let gap = on.distance(edge.root);
    if gap.is_nan() || gap > FOOT_ROOT_GAP {
        return Ok(None);
    }
    let (lo, hi) = (edge.domain.min(), edge.domain.max());
    let uv = Point2::new(uv.x.max(lo.x).min(hi.x), uv.y.max(lo.y).min(hi.y));
    let Some(p) = surface
        .evaluate(k, uv, 0, 0, EvaluateFlags::default())?
        .first()
        .and_then(|r| r.first())
        .copied()
    else {
        return Ok(None);
    };
    if (p - edge.root).dot(edge.b) <= 0.0 {
        return Ok(None);
    }
    // where the proof cannot decide (no form, or a form that is only near the face), the
    // foot is judged as before the proof came: by its Newton correction
    let support = match support {
        Some(s) if form_is_the_surface(k, surface)? => s,
        _ => return rim_foot_estimated(k, surface, edge, uv, gap),
    };
    // so too where the point cannot be placed on the form, the test holds no box, or the box
    // cannot be enclosed: the proof has not decided, so the foot is not refused for it
    let Some(x0) = support.place(k, p, None)? else {
        return rim_foot_estimated(k, surface, edge, uv, gap);
    };
    // the foot's equations on the form, `w = S − e`: `G₁ = w·e′`, `G₂ = |w|² − z²`
    let root = V3::<Ivl>::from_vec3(Vec3::new(edge.root.x, edge.root.y, edge.root.z));
    let tangent = V3::<Ivl>::from_vec3(edge.tangent);
    let zz = Ivl::from(edge.z) * Ivl::from(edge.z);
    let two = Ivl::from(2.0);
    let read = |x: [Ivl; 2]| -> Result<Option<[V3<Ivl>; 3]>> {
        Ok(support
            .partials(x, 1)?
            .map(|s| [isub(s.at(0, 0), root), s.at(1, 0), s.at(0, 1)]))
    };
    let value = |x: [Ivl; 2]| -> Result<Option<[Ivl; 2]>> {
        Ok(read(x)?.map(|[w, _, _]| [idot(w, tangent), idot(w, w) - zz]))
    };
    let jacobian = |x: [Ivl; 2]| -> Result<Option<[[Ivl; 2]; 2]>> {
        Ok(read(x)?.map(|[w, su, sv]| {
            [
                [idot(su, tangent), two * idot(w, su)],
                [idot(sv, tangent), two * idot(w, sv)],
            ]
        }))
    };
    let Some((held, _)) = krawczyk_about([x0.x, x0.y], &value, &jacobian)? else {
        return rim_foot_estimated(k, surface, edge, uv, gap);
    };
    let Some(foot) = support.partials(held, 0)? else {
        return rim_foot_estimated(k, surface, edge, uv, gap);
    };
    // the largest distance from the point to the foot the equations name, enclosed, and how
    // wide the form's own enclosure of the foot is (its rounding: a plane's form is a wide net)
    let foot = foot.at(0, 0);
    let off = ivl_off(foot, p);
    let (_, spread) = ivl_mid(foot);
    let near = off.is_finite()
        && off <= 2.0 * gap + edge.tol + spread
        && off <= 2.0 * FOOT_ROOT_GAP + edge.tol;
    Ok(near.then_some((p, uv)))
}

/// Whether `surface`'s NURBS form ([`ProofSupport::of`]) is the surface itself, to rounding,
/// so that a foot proved on the form is a foot on the surface. A procedural blend's form and
/// a ball patch's are their nets, only near their definitions (a procedural blend's within
/// its bound): near a tangency a foot on the net can lie farther from the definition's foot
/// than that bound, so [`rim_foot`] proves no foot on them (it estimates it instead).
///
/// # Errors
///
/// Those of reading the surface's kind.
fn form_is_the_surface(k: &Kernel, surface: &Surface) -> Result<bool> {
    use crate::surface::surface::SurfaceKind;
    Ok(!matches!(
        surface.kind_with_nurb(k)?,
        SurfaceKind::ProceduralBlend(_) | SurfaceKind::BallPatch(_)
    ))
}

/// [`rim_foot`] where the foot cannot be proved on a form that is the face: the point at
/// `uv` (already held to the domain) is judged by the foot's Newton correction from it, as
/// a length on the support (`|S_u su + S_v sv|`), which is its distance from the foot the
/// equations name to first order, the remainder of the order of its square over the leg.
/// It is the foot where that correction is at most twice the root's `gap` plus the solve's
/// tolerance and the point lies on the face's side. This is the check rim feet had before
/// the proof, kept so that welds on such faces build as they did.
///
/// # Errors
///
/// Those of the evaluation.
fn rim_foot_estimated(
    k: &Kernel,
    surface: &Surface,
    edge: &RimEdge<'_>,
    uv: Point2,
    gap: f64,
) -> Result<Option<(Point3, Point2)>> {
    let d = surface.evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
    let (Some(&p), Some(&du), Some(&dv)) = (
        d.first().and_then(|r| r.first()),
        d.get(1).and_then(|r| r.first()),
        d.first().and_then(|r| r.get(1)),
    ) else {
        return Ok(None);
    };
    // the equations and their Newton step at the point, as [`newton`] takes it
    let w = p - edge.root;
    let f1 = w.dot(edge.tangent);
    let f2 = w.dot(w) - edge.z * edge.z;
    let (a11, a12) = (du.dot(edge.tangent), dv.dot(edge.tangent));
    let (a21, a22) = (2.0 * w.dot(du), 2.0 * w.dot(dv));
    let det = a11 * a22 - a12 * a21;
    if det.abs() <= f64::EPSILON * (a11.abs() + a12.abs()) * (a21.abs() + a22.abs()) {
        return Ok(None);
    }
    let su = (f1 * a22 - f2 * a12) / det;
    let sv = (a11 * f2 - a21 * f1) / det;
    // how far the point is from the foot the equations name
    let off = (du * su + dv * sv).length();
    let near = off.is_finite() && off <= 2.0 * gap + edge.tol;
    Ok((near && w.dot(edge.b) > 0.0).then_some((p, uv)))
}

/// How far from the root [`FootBlend::of_faces`] steps along a side to read whether the face
/// holds it: the bead's fit tolerance, the least the bead is made to, and a thousand times a
/// face's zone tolerance (`1e-5`), within which a point next to the face's boundary
/// classifies as on it either side.
const SIDE_STEP: f64 = WELD_FIT_TOLERANCE;

/// Whether the face use `fu` of `body` bounds a void: the infinite region, or a region the
/// kernel classifies as void (a cavity). A region it is unsure of is refused, not guessed
/// (`crate::mass::integrator::properties::region_material`): read as void, a face whose upward
/// use is on it would take the material side as its outer side.
///
/// # Errors
///
/// [`SolidError::UnsureRegion`] for a region the kernel is unsure of;
/// [`SolidError::NotFound`] for a dangling id.
fn on_a_void(body: &Brep, fu: crate::topology::FaceuseId) -> Result<bool> {
    let Some(shell) = body.faceuse(fu)?.shell else {
        return Ok(false);
    };
    let region = body.shell(shell)?.region;
    if region == body.infinite_region() {
        return Ok(true);
    }
    match region {
        Some(r) => Ok(!crate::mass::integrator::properties::region_material(
            body, r,
        )?),
        None => Ok(false),
    }
}

/// What [`FootBlend::of_faces`] reads at a parameter of the joint: the root, and for each
/// support the root's parameters on it, `n_i x e'` and the face's outward normal.
type Reading = (Point3, [(Point2, Vec3, Vec3); 2]);

/// The most times [`FootBlend::section_face`] doubles its stations.
const REFINEMENTS: usize = 9;

impl FootBlend {
    /// The section face of the foot blend with the legs `legs` and the bead's face `face` (one
    /// arc at a sagitta, `0`: the chord, `> 0` convex, `< 0` concave; or two halves, each its own
    /// arc over its half-chord, [`BeadFace::Halves`]; a plain `f64` is the arc): at each station
    /// the chord between the two feet, or the circular arc between them at the sagitta in the
    /// station's plane (bulging away from the root for a positive sagitta), or the two halves'
    /// arcs meeting on the chord's middle, and through those sections a
    /// rational net, `u` the leader's parameter over the edge's interval, `v` from foot 1 (0)
    /// to foot 2 (1). The arcs are interpolated in homogeneous form (cubic in `u`) at stations
    /// on each of the leader's knots (at least four), doubled between them until, at the
    /// midpoint between each two stations, the net holds the feet, the section's middle and
    /// the root within `tol`. Where its feet's series are enclosed the net is instead the
    /// cubic Hermite net through the section's rows and their rates, **certified** within
    /// `tol` of the true section ([`FootBlend::chord_net`], [`FootBlend::arc_net`]; the root
    /// still sampled); elsewhere it is exact at its stations and between them **sampled** at
    /// one point per interval, not bounded.
    ///
    /// For two halves this is the whole net, kinked along its middle column (v = 1/2): not a
    /// valid single face of a body, whose faces are G1 inside. A body takes a face per half,
    /// split on that column (`split_halves`, as [`FootBlend::add_span`] builds them).
    ///
    /// # Errors
    ///
    /// Native invalid input for a leg that is not positive; those of the feet's proof, which
    /// runs before a station of the net is made ([`FootBlend::prove_feet`]: a foot with no
    /// toe at its leg on its face's side, with a leg at which that side's feet are proved or
    /// with no size; feet not proved); an arc that would cut into a face somewhere along the
    /// joint (the sagitta that fits, [`FootBlend::sagitta_within`]); a Newton that does not
    /// converge ([`BlendFailure::StationDidNotConverge`]); a net that does not hold within
    /// `tol` after its refinements ([`BlendFailure::SkinPastStationCap`]); those of the arcs
    /// and the interpolation.
    pub fn section_face(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
        tol: f64,
    ) -> Result<Surface> {
        Ok(Surface::from(
            self.whole_segment(k, legs, face.into(), tol)?.face,
        ))
    }

    /// The segment over the whole interval ([`FootBlend::segment`]), its sagitta below the
    /// bound at every parameter first ([`FootBlend::sagitta_within`]).
    fn whole_segment(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: BeadFace,
        tol: f64,
    ) -> Result<Segment> {
        let (lo, hi) = (self.interval.min(), self.interval.max());
        self.sagitta_within(k, legs, face, [lo, hi])?;
        self.segment(k, legs, face, tol, lo, hi, None)
    }

    /// Refuses a sagitta above the one that fits over `span`
    /// ([`FootBlend::sagitta_bound`]: between two planes the planar bead's own size, else the
    /// float below the lower end proved over the span's own pieces), the size a fit is named
    /// from, span by span ([`FootBlend::sagitta_that_fits`]). The refusal names that size,
    /// once the feet are proved over the span ([`FootBlend::prove_within`]). A face of two
    /// halves is read half by half ([`FacePart::of`], a concave one first), a half at 0 not at
    /// all; the refusal names the half and its own size.
    ///
    /// # Errors
    ///
    /// [`crate::error::blend::NoRoomReason::BeadCutsFace`] with the sagitta that
    /// fits ([`FitMeasure::Sagitta`], or the half's measure), at the leader's point the least
    /// bound is near; as [`FootBlend::sagitta_that_fits`].
    fn sagitta_within(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: BeadFace,
        span: [f64; 2],
    ) -> Result<()> {
        for part in FacePart::of(face) {
            if part.sagitta == 0.0 {
                continue;
            }
            let (fit, at) = self.sagitta_bound(k, legs, part, span)?;
            if part.sagitta.abs() <= fit {
                continue;
            }
            self.prove_within(k, legs, core::slice::from_ref(&span))?;
            let (root, _) = self.root_at(k, at)?;
            let measure = part.measure();
            return Err(self
                .miss_error(
                    Miss::Cuts {
                        t: at,
                        root,
                        measure,
                    },
                    Some(fit),
                )
                .into_error());
        }
        Ok(())
    }

    /// The proof of the feet ([`FootBlend::prove_feet`]) over the whole interval, as
    /// [`Self::section_face`] with the same arguments runs it.
    ///
    /// # Errors
    ///
    /// Those of [`Self::section_face`].
    pub fn prove_section(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
        tol: f64,
    ) -> Result<FeetProof> {
        Ok(self.whole_segment(k, legs, face.into(), tol)?.proof.counts)
    }

    /// The proved distance of [`Self::section_face`]'s net (with the same arguments) from the
    /// true section: `Some` where the net is certified ([`FootBlend::chord_net`],
    /// [`FootBlend::arc_net`]: its feet's series enclosed), `None` where it is sampled.
    ///
    /// # Errors
    ///
    /// Those of [`Self::section_face`].
    pub fn section_bound(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
        tol: f64,
    ) -> Result<Option<f64>> {
        Ok(self.whole_segment(k, legs, face.into(), tol)?.bound)
    }

    /// [`Self::section_face`] over the leader's parameters `a..b` inside its interval, with
    /// its sides (the feet's curves) through the same stations and the root's curve, the
    /// joint's own there ([`FootBlend::joint_piece`]) or else through those stations; with
    /// `ramp`, `a..b` is its zone and each station's legs and sagittas (both halves' alike,
    /// [`BeadFace::scaled`]) are the weld's times its share there, the tip's section the root
    /// alone.
    ///
    /// # Errors
    ///
    /// Those of [`Self::section_face`]; native invalid input for a ramp whose zone is not
    /// `a..b`.
    #[allow(clippy::too_many_arguments)]
    fn segment(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: BeadFace,
        tol: f64,
        a: f64,
        b: f64,
        ramp: Option<FootRamp>,
    ) -> Result<Segment> {
        crate::profile::profile_scope!(k, "weld::foot::segment");
        check_legs(legs)?;
        face.check()?;
        if let Some(r) = ramp {
            let [lo, hi] = r.piece();
            let gap = 1e-12 * (1.0 + a.abs().max(b.abs()));
            if (lo - a).abs() > gap || (hi - b).abs() > gap || r.shape == BeadEnd::Square {
                return Err(SolidError::invalid_input(
                    OP,
                    "a shaped end's zone is its segment, tapered or rounded",
                ));
            }
        }
        let law = LegLaw { legs, ramp };
        let share = |t: f64| ramp.map_or(1.0, |r| r.share(t));
        let scaled = |t: f64| (law.at(t), face.scaled(share(t)));
        // the feet proved over the segment first, each side on pieces the segment sets
        // itself: the proof is the definition's, not the net's, and a leg too large is
        // refused here, with a leg that is proved over the segment. A shaped end's zone is
        // proved under its leg law, over the part of it the proof reaches
        // ([`LegLaw::proved`])
        let proof = self.prove_law(k, law, [a, b])?;
        // the net's stations take their feet from the pieces just proved, not from a search;
        // a zone's stations nearer its tip than the proof reaches are searched (sampled, not
        // proved)
        let forms = self.proof_forms(k)?;
        // what the series of every span read, made once
        let read = self.series_forms(&forms)?;
        let [proved_lo, proved_hi] = law.proved([a, b]);
        let mut breaks = vec![a];
        breaks.extend(
            self.breaks()?
                .into_iter()
                .filter(|&x| x > a + 1e-9 * (b - a) && x < b - 1e-9 * (b - a)),
        );
        breaks.push(b);
        // the root is the joint itself: exact, so another bead that ends on it meets it there
        let joint = self.joint_piece(k, a, b)?;
        // at least four stations, the cubic's least
        let spans = breaks.len().saturating_sub(1).max(1);
        let mut count = 3_usize.div_ceil(spans).max(1);
        let mut worst = f64::INFINITY;
        let mut made = 0;
        for _ in 0..REFINEMENTS {
            // each station's net parameter and the leader's, the same but in a rounded end's
            // zone (its net runs in the angle)
            let pairs: Vec<(f64, f64)> = if let Some(r) = ramp {
                r.stations((count * spans).max(4))
            } else {
                // each span between the leader's knots split evenly: a station on every knot,
                // where the leader may turn less smoothly
                let mut stations = Vec::new();
                for pair in breaks.windows(2) {
                    let &[lo, hi] = pair else { continue };
                    stations.extend((0..count).map(|i| lo + (hi - lo) * i as f64 / count as f64));
                }
                if let Some(&last) = breaks.last() {
                    stations.push(last);
                }
                stations.into_iter().map(|t| (t, t)).collect()
            };
            let params: Vec<f64> = pairs.iter().map(|p| p.0).collect();
            let stations: Vec<f64> = pairs.iter().map(|p| p.1).collect();
            let station_of = |u: f64| ramp.map_or(u, |r| r.station_of(u));
            made = stations.len();
            let mut rows = Vec::new();
            let mut roots = Vec::new();
            let mut solved: Vec<FootStation> = Vec::new();
            for &t in &stations {
                let (z, h) = scaled(t);
                if share(t) == 0.0 {
                    // the tip: the section the root alone, its weights the next row's
                    let s = self.tip_station(k, t, solved.last())?;
                    rows.push((vec![s.root; if is_chord(face) { 2 } else { 5 }], Vec::new()));
                    roots.push(s.root);
                    solved.push(s);
                    continue;
                }
                let proved = (t >= proved_lo && t <= proved_hi).then_some((&forms, &proof.sides));
                match self.section_rows(k, t, z, h, solved.last(), proved)? {
                    Ok((row, s)) => {
                        if ramp.is_some() {
                            self.ramp_sagitta(k, &s, h)?;
                        }
                        rows.push(row);
                        roots.push(s.root);
                        solved.push(s);
                    }
                    Err(miss) => return Err(self.law_refusal(k, miss, &[[a, b]], law)?),
                }
            }
            weigh_tips(&mut rows)?;
            // the net certified where the segment has no shaped end (its net parameter is the
            // leader's, its legs and sagitta the weld's) and its feet's series are enclosed;
            // else the net through the rows, sampled
            let certified = match ramp {
                Some(_) => Chord::NotEnclosed,
                None if is_chord(face) => self.chord_net(k, legs, &solved, tol, &read)?,
                None => self.arc_net(k, legs, &solved, face, tol, &read)?,
            };
            let (net, feet, bound) = match certified {
                Chord::Net(net, feet, bound) => (net, feet, Some(bound)),
                Chord::Over(bound) => {
                    worst = bound;
                    count *= 2;
                    continue;
                }
                Chord::NotEnclosed => {
                    let (net, feet) = net_through_rows(&params, &rows, face)?;
                    (net, feet, None)
                }
            };
            // the root's curve in the leader's own parameter (in the angle it would stand still
            // at a rounded end's tip)
            let root = match &joint {
                Some(joint) => joint.clone(),
                None => through_at(&roots, &stations)?,
            };
            // sampled, not proved: at the midpoint between each two stations (in the net's
            // parameter), the root, and where the net is not certified the feet and the
            // section's middle
            worst = bound.unwrap_or(0.0);
            for (j, pair) in params.windows(2).enumerate() {
                let &[lo, hi] = pair else { continue };
                let u = 0.5 * (lo + hi);
                let t = station_of(u);
                // a certified net is proved between its stations: its root alone is asked
                if bound.is_some() {
                    worst = worst.max(root.evaluate_point(t)?.distance(self.root_at(k, t)?.0));
                    continue;
                }
                let (z, h) = scaled(t);
                let proved = (t >= proved_lo && t <= proved_hi).then_some((&forms, &proof.sides));
                let made = self.section_rows(k, t, z, h, solved.get(j), proved)?;
                let (row, s) = match made {
                    Ok(made) => made,
                    Err(miss) => {
                        return Err(self.law_refusal(k, miss, &[[a, b]], law)?);
                    }
                };
                if ramp.is_some() {
                    self.ramp_sagitta(k, &s, h)?;
                }
                let (Some(&first), Some(&last)) = (row.0.first(), row.0.last()) else {
                    continue;
                };
                let middle = section_middle(&row.0, h);
                let mut wants = vec![(0.0, first), (0.5, middle), (1.0, last)];
                // and each half's apex, where its bulge stands
                if let BeadFace::Halves(_) = h {
                    let section = section_curve(&row.0, &row.1, h)?;
                    for v in [0.25, 0.75] {
                        wants.push((v, section.evaluate_point(v)?));
                    }
                }
                for (v, want) in wants {
                    let got = net.evaluate_point(Point2::new(u, v))?;
                    worst = worst.max(got.distance(want));
                }
                worst = worst.max(root.evaluate_point(t)?.distance(s.root));
            }
            if worst <= tol {
                let start_uv = solved
                    .first()
                    .map_or([Point2::new(0.0, 0.0); 2], |s| s.root_uv);
                return Ok(Segment {
                    face: net,
                    feet,
                    root,
                    start_uv,
                    proof,
                    bound,
                });
            }
            count *= 2;
        }
        Err(SolidError::blend(
            OP,
            BlendFailure::SkinPastStationCap {
                asked: tol,
                reached: worst,
                stations: made,
                rounds: REFINEMENTS,
            },
        ))
    }

    /// The joint's own curve over the leader's parameters `a..b`: the leader trimmed there, in
    /// its own parameter. `None` where the trim fails, or where an end of it is off the root at
    /// `a` or `b` by more than the kernel's zone tolerance, within which two points are one
    /// vertex (a trim moves an end onto a knot right beside it, and drops an end piece shorter
    /// than that tolerance).
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn joint_piece(&self, k: &Kernel, a: f64, b: f64) -> Result<Option<BSplineCurve>> {
        let Some(piece) = self.leader.trimmed(k, a, b)? else {
            return Ok(None);
        };
        let zone = crate::geom::tol::zone_tol3d(k, crate::geom::tol::USE_DEFAULT);
        let over = piece.natural_interval();
        for (t, end) in [(a, over.min()), (b, over.max())] {
            let (root, _) = self.root_at(k, t)?;
            if root.distance(piece.evaluate_point(end)?) > zone {
                return Ok(None);
            }
        }
        Ok(Some(piece))
    }

    /// Whether the joint runs straight between two planes, read from the blend's own parts:
    /// both supports planes and the leader's control points on one line, to rounding. The
    /// edge's reading ([`FootBlend::of_edge`], which keeps the wedge) says so only where this
    /// does; a definition's blend ([`FootBlendDefinition::blend`]) has no edge to read, so
    /// what a build and its rebuild have to decide alike is decided from here.
    ///
    /// # Errors
    ///
    /// Those of reading the leader's control points.
    pub fn straight_between_planes(&self) -> Result<bool> {
        let flat = |side: &FootSide| {
            matches!(
                side.surface.geometry().kind(),
                crate::surface::surface::p2::SurfaceKind::Plane(_)
            )
        };
        if !self.sides.iter().all(flat) {
            return Ok(false);
        }
        let (points, _) = self.leader.control_polygon()?;
        let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
            return Ok(false);
        };
        let run = last - first;
        let length = run.length();
        if length <= 0.0 {
            return Ok(false);
        }
        let dir = run * (1.0 / length);
        // a control point off the line by rounding only: a few ulps of the leader's length
        let slack = 1e-12 * (1.0 + length);
        Ok(points.iter().all(|&p| {
            let v = p - first;
            (v - dir * v.dot(dir)).length() <= slack
        }))
    }

    /// Refuses a shaped end's section at the station `s` whose face `face` (the weld's, scaled
    /// with the section) has a sagitta, the arc's or a half's, not below the station's bound
    /// ([`FootBlend::station_bound`]). Sampled, at the end's stations and between them, as the
    /// end's net is: the bound proved over the span ([`FootBlend::sagitta_within`]) is the
    /// full section's, and a section at smaller legs has its own on a curved support.
    /// On a straight joint between two planes nothing is read: the bound is the legs' times a
    /// number of the wedge alone, so the scaled sagitta is below the scaled section's bound
    /// wherever the weld's is below the full section's, which the span's check has shown (the
    /// planar bead's own size; a station's bound in floats could miss it by a last place).
    /// That joint is known from the blend's own parts
    /// ([`FootBlend::straight_between_planes`]), so a definition's rebuild, whose blend keeps
    /// no wedge, skips the station's bound where its build did: read there, a convex sagitta
    /// between the overhang bound and the planar bead's would build and then not rebuild.
    ///
    /// # Errors
    ///
    /// [`crate::error::blend::NoRoomReason::BeadCutsFace`] at the station's root,
    /// naming the arc or the half, with no size; those of [`FootBlend::station_bound`].
    fn ramp_sagitta(&self, k: &Kernel, s: &FootStation, face: BeadFace) -> Result<()> {
        if self.planar.is_some() || self.straight_between_planes()? {
            return Ok(());
        }
        for part in FacePart::of(face) {
            if part.sagitta != 0.0 && part.sagitta.abs() >= self.station_bound(k, s, part)? {
                return Err(self
                    .miss_error(
                        Miss::Cuts {
                            t: s.t,
                            root: s.root,
                            measure: part.measure(),
                        },
                        None,
                    )
                    .into_error());
            }
        }
        Ok(())
    }

    /// The station at a tip, `t`: the root, both feet on it, its parameters on each support
    /// (near `near`'s).
    ///
    /// # Errors
    ///
    /// A defect where the root does not drop onto a support; those of the evaluations.
    fn tip_station(&self, k: &Kernel, t: f64, near: Option<&FootStation>) -> Result<FootStation> {
        let (root, tangent) = self.root_at(k, t)?;
        let mut root_uv = [Point2::new(0.0, 0.0); 2];
        for (i, (side, uv)) in self.sides.iter().zip(root_uv.iter_mut()).enumerate() {
            let domain = side.surface.natural_uv_domain_with_nurb(k)?;
            let guess = near.and_then(|s| s.root_uv.get(i).copied());
            *uv = dropped(k, &side.surface, &domain, root, guess)?
                .ok_or_else(|| defect("dropping a tip's root onto its support found no parameter, though the leader runs on that support"))?;
        }
        Ok(FootStation {
            t,
            root,
            tangent,
            feet: [root; 2],
            uv: root_uv,
            root_uv,
        })
    }

    /// `miss` with "no toe at the leg" decided from the face's section where the foot's
    /// solve did not converge (#23874): such a miss is "no toe" where some station of
    /// `segments` (`miss`'s own first, then each segment's [`FootBlend::proof_stations`]) has
    /// every point of that side's face in its plane nearer the root than the leg
    /// ([`FootBlend::reach_below`]): the section leaves the root at distance 0 and is
    /// continuous, so it meets the leg's circle only where it reaches it. The miss then is
    /// "no toe" at that station, refused with the leg that builds; otherwise it stays a
    /// station that did not converge. A "no toe" the solve itself ended on (the other side,
    /// where the equations are singular, the rim of the support's domain, a graze) is left as
    /// it is: the bound takes every piece of the face's section in the plane, not only the
    /// one from the root, so it does not prove those (a face cut by a hole, a rod's far side)
    /// and they stay as the solve gave them. Any other miss is as it is.
    ///
    /// Each station's leg is the leg law's there (`law`): in a tapered or rounded end's
    /// zone the leg falls to the tip, so a face that does not reach the weld's leg may still
    /// reach the leg at the station, and only the station's own leg decides. A station with
    /// no positive leg there (the tip) decides nothing.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn decided(&self, k: &Kernel, miss: Miss, segments: &[[f64; 2]], law: LegLaw) -> Result<Miss> {
        let Miss::Foot {
            t,
            side,
            kind: MissKind::NotConverged { .. },
        } = miss
        else {
            return Ok(miss);
        };
        let mut stations = vec![t];
        for &[a, b] in segments {
            stations.extend(self.proof_stations(a, b)?);
        }
        for at in stations {
            let Some(z) = law.leg(side, at) else {
                return Ok(miss);
            };
            if z > 0.0 && self.reach_below(k, side, at, z)? {
                return Ok(Miss::Foot {
                    t: at,
                    side,
                    kind: MissKind::NoToe,
                });
            }
        }
        Ok(miss)
    }

    /// Whether every point of support `i`'s face in the station plane at the leader's
    /// parameter `t` (through the root, square to the leader) lies nearer the root than `z`,
    /// proved: the support's form ([`ProofSupport`]) over its domain, cut into cells, each
    /// cell's points enclosed and clipped to the face's box (every point of the face lies in
    /// it); a cell is set aside where its points miss the plane or all lie nearer than `z`,
    /// and cut in two across its wider side (as a share of the domain) otherwise, down to
    /// `REACH_SMALLEST` of the domain and at most `REACH_CELLS` cells. `false` where a cell
    /// reaches `z` at that size, the work runs out, or there is no form, box or bounded
    /// domain: then "no toe" is not proved here, which is never a claim that a toe exists.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn reach_below(&self, k: &Kernel, i: usize, t: f64, z: f64) -> Result<bool> {
        use crate::blend::fillet_section::series::V3;
        let (Some(side), Some(Some(face_box))) = (self.sides.get(i), self.boxes.get(i)) else {
            return Ok(false);
        };
        let Some(form) = ProofSupport::of(k, &side.surface)? else {
            return Ok(false);
        };
        let (root, tangent) = self.root_at(k, t)?;
        let (lo, hi) = (form.domain.min(), form.domain.max());
        let (wu, wv) = (hi.x - lo.x, hi.y - lo.y);
        if !(wu.is_finite() && wv.is_finite() && wu > 0.0 && wv > 0.0) {
            return Ok(false);
        }
        let (bmin, bmax) = (face_box.min(), face_box.max());
        let clip = |c: Ivl, a: f64, b: f64| -> Option<Ivl> {
            let (l, h) = (c.lo.max(a), c.hi.min(b));
            (l <= h).then(|| Ivl::checked(l, h))
        };
        let mut cells = vec![[Ivl::checked(lo.x, hi.x), Ivl::checked(lo.y, hi.y)]];
        let mut budget = REACH_CELLS;
        while let Some(cell) = cells.pop() {
            k.check_cancelled(OP)?;
            let Some(left) = budget.checked_sub(1) else {
                return Ok(false);
            };
            budget = left;
            // `None`: a cell across a whole period or not enclosed, cut further
            if let Some(p) = form.partials(cell, 0)? {
                let p = p.at(0, 0);
                let (Some(x), Some(y), Some(w)) = (
                    clip(p.x, bmin.x, bmax.x),
                    clip(p.y, bmin.y, bmax.y),
                    clip(p.z, bmin.z, bmax.z),
                ) else {
                    continue;
                };
                let s = x
                    .sub_ulp(Ivl::from(root.x))
                    .mul_ulp(Ivl::from(tangent.x))
                    .add_ulp(y.sub_ulp(Ivl::from(root.y)).mul_ulp(Ivl::from(tangent.y)))
                    .add_ulp(w.sub_ulp(Ivl::from(root.z)).mul_ulp(Ivl::from(tangent.z)));
                if s.lo > 0.0 || s.hi < 0.0 {
                    continue;
                }
                if ivl_off(V3 { x, y, z: w }, root) < z {
                    continue;
                }
            }
            let [u, v] = cell;
            let (du, dv) = ((u.hi - u.lo) / wu, (v.hi - v.lo) / wv);
            if du.max(dv) <= REACH_SMALLEST {
                return Ok(false);
            }
            if du >= dv {
                let m = 0.5 * (u.lo + u.hi);
                cells.push([Ivl::checked(u.lo, m), v]);
                cells.push([Ivl::checked(m, u.hi), v]);
            } else {
                let m = 0.5 * (v.lo + v.hi);
                cells.push([u, Ivl::checked(v.lo, m)]);
                cells.push([u, Ivl::checked(m, v.hi)]);
            }
        }
        Ok(true)
    }

    /// The refusal of `miss`, met in the segments `segments` with the legs `legs`: where it is
    /// a leg's (no toe at the leg), with a leg on that side at which its feet are proved over
    /// those segments ([`FootBlend::leg_fit`]), or with no size where no such leg is found.
    ///
    /// # Errors
    ///
    /// Those of the evaluations of the fit's search.
    fn refusal(
        &self,
        k: &Kernel,
        miss: Miss,
        segments: &[[f64; 2]],
        legs: [f64; 2],
    ) -> Result<SolidError> {
        self.law_refusal(k, miss, segments, LegLaw::whole(legs))
    }

    /// [`FootBlend::refusal`] of a miss met under the leg law `law`: "no toe" is decided
    /// against the law's leg at each station ([`FootBlend::decided`]); the leg that fits is
    /// the weld's (the law's legs), the size the weld names, searched as for any miss.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::refusal`].
    fn law_refusal(
        &self,
        k: &Kernel,
        miss: Miss,
        segments: &[[f64; 2]],
        law: LegLaw,
    ) -> Result<SolidError> {
        let miss = self.decided(k, miss, segments, law)?;
        let fit = match miss {
            Miss::Foot {
                t,
                side,
                kind: MissKind::NoToe,
            } => self.leg_fit(k, side, segments, Some(t), law.legs)?,
            // (an arc past its bound is refused with its size where the bound is proved,
            // `add_span`)
            Miss::Cuts { .. } | Miss::Foot { .. } => None,
        };
        Ok(self.miss_error(miss, fit).into_error())
    }

    /// The parameters the proofs over the segment `a..b` start from, set by the segment
    /// alone: its ends and the leader's knots inside it, and each stretch between two of
    /// them split evenly so that there are at least four in all (the first stations
    /// [`FootBlend::segment`] makes its net through). Neither the legs, the sagitta nor the
    /// net's tolerance moves them, so a proof over a segment is the same wherever it is run.
    ///
    /// # Errors
    ///
    /// Those of the knots.
    fn proof_stations(&self, a: f64, b: f64) -> Result<Vec<f64>> {
        let mut breaks = vec![a];
        breaks.extend(
            self.breaks()?
                .into_iter()
                .filter(|&x| x > a + 1e-9 * (b - a) && x < b - 1e-9 * (b - a)),
        );
        breaks.push(b);
        // at least four stations: three stretches' worth between the breaks
        let count: usize = match breaks.len() {
            0..=2 => 3,
            3 => 2,
            _ => 1,
        };
        let mut stations = Vec::new();
        for (&lo, &hi) in breaks.iter().zip(breaks.iter().skip(1)) {
            stations.extend((0..count).map(|i| lo + (hi - lo) * i as f64 / count as f64));
        }
        stations.push(b);
        Ok(stations)
    }

    /// The leader's interval split at its curve's knots inside it, ends included, ascending.
    ///
    /// # Errors
    ///
    /// Those of the knots.
    fn breaks(&self) -> Result<Vec<f64>> {
        let (lo, hi) = (self.interval.min(), self.interval.max());
        let mut breaks = vec![lo];
        let (knots, _) = self.leader.knots(None)?;
        let gap = 1e-9 * (hi - lo);
        breaks.extend(knots.into_iter().filter(|&x| x > lo + gap && x < hi - gap));
        breaks.push(hi);
        Ok(breaks)
    }

    /// One station's section as control rows across, and the station, its feet solved from
    /// the segment's proved pieces `proved` ([`FootBlend::proved_station`]), or searched
    /// where there are none ([`FootBlend::try_station`]: a shaped end's zone nearer its tip
    /// than its proof reaches, and the section a zone's length is read from): the chord's two
    /// feet (weights 1), or the arc's five rows of [`BeadArc::rows`] with their weights, or the
    /// two halves' five of [`half_rows`]; or
    /// the miss: a foot not found. The sagitta is not read against its bound here: a span's is
    /// below the bound at every parameter before its stations are made
    /// ([`FootBlend::add_span`]).
    ///
    /// [`BeadArc::rows`]: crate::surface::procedural_blend::bead::BeadArc::rows
    /// [`half_rows`]: crate::surface::procedural_blend::bead::half_rows
    fn section_rows(
        &self,
        k: &Kernel,
        t: f64,
        legs: [f64; 2],
        face: BeadFace,
        near: Option<&FootStation>,
        proved: Option<ProvedFeet<'_>>,
    ) -> Result<std::result::Result<(SectionRow, FootStation), Miss>> {
        crate::profile::profile_scope!(k, "weld::foot::section_rows");
        use crate::surface::procedural_blend::bead::{half_rows, BeadArc};
        let made = match proved {
            Some(proved) => self.proved_station(k, t, legs, proved, near)?,
            None => self.try_station(k, t, legs, near)?,
        };
        let s = match made {
            Ok(s) => s,
            Err(miss) => return Ok(Err(miss)),
        };
        let [a, b] = s.feet;
        if is_chord(face) {
            return Ok(Ok(((vec![a, b], vec![1.0, 1.0]), s)));
        }
        let convex = (a + (b - a) * 0.5) - s.root;
        let (row, w) = match face {
            BeadFace::Arc(sagitta) => BeadArc::new(a, b, s.tangent, convex, sagitta)?.rows(),
            BeadFace::Halves(sagittas) => half_rows(a, b, s.tangent, convex, sagittas)?,
        };
        Ok(Ok(((row.to_vec(), w.to_vec()), s)))
    }
}

/// One station's section across: its control points and their weights.
type SectionRow = (Vec<Point3>, Vec<f64>);

/// One segment of a foot blend over `a..b`: its section face's net, the net's two sides (the
/// feet's curves, foot 1's and foot 2's), all through the same stations, and the root's curve,
/// the joint's own there ([`FootBlend::joint_piece`]) or else through those stations too.
struct Segment {
    face: BSplineSurface,
    feet: [BSplineCurve; 2],
    root: BSplineCurve,
    /// The root's parameters on each support at the segment's start.
    start_uv: [Point2; 2],
    /// The feet's proof over the segment, with each side's proved pieces.
    proof: SegmentProof,
    /// The section face's proved distance from the true section ([`FootBlend::chord_net`]),
    /// where it is certified.
    bound: Option<f64>,
}

/// The cubic through `points` at the parameters `stations`.
///
/// # Errors
///
/// Those of the interpolation.
fn through_at(points: &[Point3], stations: &[f64]) -> Result<BSplineCurve> {
    use crate::nurbs::crv_fit::p1::ParamMethod;
    BSplineCurve::create_interpolating_curve_with_params(
        ParamMethod::ChordLength,
        3,
        3,
        points,
        &[],
        None,
        false,
        Some(stations),
    )
}

/// The middle across of a section row: the chord's midpoint, or the arc's apex (its middle
/// control point), or the chord's middle where two halves meet (theirs).
fn section_middle(row: &[Point3], face: BeadFace) -> Point3 {
    if is_chord(face) {
        match (row.first(), row.last()) {
            (Some(&a), Some(&b)) => a + (b - a) * 0.5,
            _ => Point3::ZERO,
        }
    } else {
        row.get(2).copied().unwrap_or(Point3::ZERO)
    }
}

/// Gives each tip's row (left with no weights: the root repeated) the weights of the row next
/// to it, so the net's weights stay the arc's along the zone.
///
/// # Errors
///
/// A defect where every row is a tip's.
fn weigh_tips(rows: &mut [SectionRow]) -> Result<()> {
    let weights: Vec<Option<Vec<f64>>> = (0..rows.len())
        .map(|i| {
            let near = [i.checked_add(1), i.checked_sub(1)];
            near.into_iter()
                .flatten()
                .filter_map(|j| rows.get(j))
                .find(|r| !r.1.is_empty())
                .map(|r| r.1.clone())
        })
        .collect();
    for (row, w) in rows.iter_mut().zip(weights) {
        if row.1.is_empty() {
            row.1 = w.ok_or_else(|| defect("a tip's row found no neighbouring row's weights, though a span holds full stations beside its tips"))?;
        }
    }
    Ok(())
}

/// The rational net through the section rows at `stations`: each row's control points in
/// homogeneous form interpolated cubic along `u` at the stations, the weights too, then
/// divided back. Across, the chord's two rows (linear) or, for an arc or two halves, five (two
/// rational quadratic pieces meeting at the middle row).
fn net_through_rows(
    stations: &[f64],
    rows: &[SectionRow],
    face: BeadFace,
) -> Result<(BSplineSurface, [BSplineCurve; 2])> {
    use crate::nurbs::b_spline_curve::KnotType;
    use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
    let across = if is_chord(face) { 2 } else { 5 };
    let mut columns: Vec<Vec<Point3>> = vec![Vec::new(); across];
    let mut weights: Vec<Vec<Point3>> = vec![Vec::new(); across];
    for (points, w) in rows {
        for (j, (column, wcol)) in columns.iter_mut().zip(weights.iter_mut()).enumerate() {
            let (Some(&p), Some(&w)) = (points.get(j), w.get(j)) else {
                return Err(defect(
                    "a section row had fewer control points or weights than the net has columns, though every row is built with the same count",
                ));
            };
            column.push(Point3::new(p.x * w, p.y * w, p.z * w));
            wcol.push(Point3::new(w, 0.0, 0.0));
        }
    }
    let through = |points: &[Point3]| through_at(points, stations);
    let mut curves = Vec::new();
    let mut wcurves = Vec::new();
    for (column, wcol) in columns.iter().zip(&weights) {
        curves.push(through(column)?);
        wcurves.push(through(wcol)?);
    }
    let first = curves
        .first()
        .ok_or_else(|| defect("the net had no column curves, though every row has its two feet"))?;
    // the net's sides v = 0 and v = 1: the feet's columns, of weight 1
    let sides = [
        first.clone(),
        curves
            .last()
            .ok_or_else(|| {
                defect("the net had no column curves, though every row has its two feet")
            })?
            .clone(),
    ];
    let (u_knots, u_mults) = first.knots(None)?;
    let count = first.control_points()?.len();
    let mut points = Vec::new();
    let mut net_weights = Vec::new();
    for i in 0..count {
        for (c, wc) in curves.iter().zip(&wcurves) {
            let p = c.control_points()?.get(i).copied().ok_or_else(|| defect("a column curve had fewer control points than the rows it was interpolated through"))?;
            let w = wc
                .control_points()?
                .get(i)
                .map(|c| c.x)
                .filter(|w| *w > 0.0)
                .ok_or_else(|| defect("a column's weight curve had fewer control points than the rows, or a weight not above zero, though it interpolates positive weights"))?;
            points.push(Point3::new(p.x / w, p.y / w, p.z / w));
            net_weights.push(w);
        }
    }
    let (v_degree, v_mults, v_knots): (usize, &[usize], &[f64]) = if is_chord(face) {
        (1, &[2, 2], &[0.0, 1.0])
    } else {
        (2, &[3, 2, 3], &[0.0, 0.5, 1.0])
    };
    let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 3,
        v_degree,
        control_points: &points,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &u_mults,
        v_multiplicities: v_mults,
        u_knots: &u_knots,
        v_knots,
        knot_type: KnotType::Unspecified,
        weights: Some(&net_weights),
        uv_domain: None,
    })?;
    Ok((net, sides))
}

/// How many segments a closed joint's bead is built in: each face then runs less than a full
/// turn round it, so no face needs a seam.
const CLOSED_SEGMENTS: usize = 4;

/// The first count of points along a rung, root excluded, at even shares of each leg.
const RUNG_POINTS: usize = 4;

/// The most points of a rung past the root: their count is doubled from [`RUNG_POINTS`]
/// until the rung holds its support to the fit tolerance.
const RUNG_POINTS_CAP: usize = 64;

/// A section face [`FootBlend::add_span`] added: the face and the leader's parameters it runs
/// over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectionFace {
    /// The face, in the body it was added to.
    pub face: FaceId,
    /// The leader's parameters it runs over.
    pub interval: [f64; 2],
    /// Its leg law, where it is a shaped end's zone.
    pub ramp: Option<FootRamp>,
    /// Which half of a face of two halves it is (0: foot 1 to the chord's middle, 1: the
    /// middle to foot 2; [`BeadFace::Halves`]); `None` for the whole section (one arc).
    pub half: Option<usize>,
}

impl FootBlend {
    /// The weld bead's body (#15129) over the whole joint: the section face, a strip on each
    /// support between the root and its foot, and, where the joint edge is open, a planar end
    /// cap at each end in the station's plane, stitched into a solid of its own, each section
    /// face keeping its definition ([`FootBlendDefinition`]). A closed joint (a branch round a
    /// tube) is built in four (`CLOSED_SEGMENTS`) segments, each face less than a turn. No part is
    /// read or changed. `face` is one arc (a plain `f64` sagitta) or two halves.
    ///
    /// # Errors
    ///
    /// Those of [`Self::add_span`] and of the closing ([`close_bead_body`]).
    pub fn body(
        &self,
        k: &mut Kernel,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
        tol: f64,
    ) -> Result<Brep> {
        let face = face.into();
        let mut body = Brep::new_with_infinite_region()?;
        body.set_editing_enabled(true);
        let (lo, hi) = (self.interval.min(), self.interval.max());
        let ends = [BeadEnd::Square; 2];
        let made = match self.add_span(k, &mut body, legs, face, tol, [lo, hi], ends) {
            Ok(made) => made,
            // a refusal's size over all of the joint, not the failed segment's alone
            Err(refused) => return Err(self.fit_over(k, legs, face, &[], refused)?),
        };
        close_bead_body(k, &mut body, tol)?;
        let weld = BeadWeld {
            legs,
            face,
            spans: vec![[lo, hi]],
            ends,
            tol,
        };
        self.define_faces(&mut body, &made, &weld)?;
        Ok(body)
    }

    /// The faces of one span `span` of the leader (inside its interval) added to `body`
    /// unstitched (several beads and spans go into one body before it is closed with
    /// [`close_bead_body`]): the section face and the two strips per segment, and at the
    /// span's start and end the shape `ends`: a square end's planar cap in the station's
    /// plane, or a shaped end's zone ([`FootRamp`]), its own segment, whose section shrinks to
    /// the root at the tip (no cap: the faces close on the tip's point). A span that is the
    /// whole of a closed joint has no ends (built in four (`CLOSED_SEGMENTS`) segments). The
    /// section faces added, with their pieces of the leader and their leg laws. A face of two
    /// halves ([`BeadFace::Halves`]) is two section faces per segment, one per half
    /// ([`SectionFace::half`]), each smooth, sharing an edge along the chord's middle (the
    /// ridge, where the halves meet with a kink); its square caps' sections are two edges, a
    /// vertex at the middle.
    ///
    /// # Errors
    ///
    /// Native invalid input for a span not inside the interval, or too short for its shaped
    /// ends (a taper's zone is the bead's height, a rounded end's its reach); those of
    /// [`Self::section_face`] and of the curves and faces.
    #[allow(clippy::too_many_arguments)]
    pub fn add_span(
        &self,
        k: &mut Kernel,
        body: &mut Brep,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
        tol: f64,
        span: [f64; 2],
        ends: [BeadEnd; 2],
    ) -> Result<Vec<SectionFace>> {
        self.add_span_capped(k, body, legs, face, tol, span, ends, [true; 2])
    }

    /// [`FootBlend::add_span`] with the square end cap at the span's start (`caps[0]`) and at
    /// its end (`caps[1]`) made only where asked. An end without its cap is left open for the
    /// faces of the span that meets it there, which the closing stitches to it: the two spans
    /// of a weld that meet across a closed joint's seam ([`FootBlend::meets_across_seam`]).
    /// The whole of a closed joint has no caps whatever `caps` says.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::add_span`].
    #[allow(clippy::too_many_arguments)]
    pub fn add_span_capped(
        &self,
        k: &mut Kernel,
        body: &mut Brep,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
        tol: f64,
        span: [f64; 2],
        ends: [BeadEnd; 2],
        caps: [bool; 2],
    ) -> Result<Vec<SectionFace>> {
        use crate::blend::fillet_cliff_overflow::{face_of_loop, LoopCurve};
        use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
        use crate::surface::plane::Plane;
        let bead = face.into();
        bead.check()?;
        let [lo, hi] = span;
        let (a, b) = (self.interval.min(), self.interval.max());
        let gap = 1e-12 * (1.0 + a.abs().max(b.abs()));
        if !(lo >= a - gap && hi <= b + gap && lo < hi) {
            return Err(SolidError::invalid_input(
                OP,
                "a span not inside its joint edge",
            ));
        }
        // the arc below its bound at every parameter of the span, before a station is made
        self.sagitta_within(k, legs, bead, span)?;
        let (cuts, ring) = self.cuts(span);
        // the segments: (from, to, leg law), in order along the span: a closed joint's
        // quarters, or an open span's shaped ends' zones and the rest between
        let segments: Vec<(f64, f64, Option<FootRamp>)> = if ring {
            cuts.iter()
                .zip(cuts.iter().skip(1))
                .map(|(&a, &b)| (a, b, None))
                .collect()
        } else {
            self.span_segments(k, legs, bead, [lo, hi], ends)?
        };
        let within: Vec<[f64; 2]> = segments.iter().map(|&(a, b, _)| [a, b]).collect();
        // each segment's net first: its feet are proved before anything of it is made
        // ([`FootBlend::segment`]), so a leg too large is refused by the proof
        let mut nets = Vec::new();
        for &(a, b, ramp) in &segments {
            nets.push(self.segment(k, legs, bead, tol, a, b, ramp)?);
        }
        let same = |curve: &BSplineCurve| LoopCurve {
            curve: Curve::from(curve.clone()),
            orient: OrientType::Same,
        };
        let opposite = |curve: &BSplineCurve| LoopCurve {
            curve: Curve::from(curve.clone()),
            orient: OrientType::Opposite,
        };
        // the cuts between and at the ends of the segments: their rungs (one per support) and
        // sections, shared by the faces either side; none at a tip
        let mut stops: Vec<(f64, bool)> = Vec::new();
        for (j, &(from, to, ramp)) in segments.iter().enumerate() {
            let tip = |t: f64| ramp.is_some_and(|r| r.tip == t);
            if j == 0 {
                stops.push((from, tip(from)));
            }
            stops.push((to, tip(to)));
        }
        let mut rungs: Vec<Option<[BSplineCurve; 2]>> = Vec::new();
        let mut sections: Vec<Option<Vec<BSplineCurve>>> = Vec::new();
        let forms = self.proof_forms(k)?;
        let plain = |j: usize| segments.get(j).is_some_and(|s| s.2.is_none());
        for (j, &(t, tip)) in stops.iter().enumerate() {
            if tip {
                rungs.push(None);
                sections.push(None);
                continue;
            }
            // a cut's feet from the pieces of the segment that starts there (the last cut's
            // from the segment that ends there); beside a shaped end's zone from the segment
            // that is not the zone, where there is one (a zone's pieces are proved without
            // their chains)
            let pick = match j.checked_sub(1) {
                Some(before) if j >= nets.len() || (!plain(j) && plain(before)) => before,
                _ => j,
            };
            let Some(net) = nets.get(pick) else {
                return Err(defect(
                    "a span had no segment, though at least one is built for every span",
                ));
            };
            let proved = (&forms, &net.proof.sides);
            let (r1, r2, section) = self.cut_curves(k, t, legs, bead, &within, proved)?;
            rungs.push(Some([r1, r2]));
            sections.push(Some(section));
        }
        let mut made = Vec::new();
        for (j, &(a, b, ramp)) in segments.iter().enumerate() {
            let (Some(seg), Some(ra), Some(rb), Some(sa), Some(sb)) = (
                nets.get(j),
                rungs.get(j),
                rungs.get(j + 1),
                sections.get(j),
                sections.get(j + 1),
            ) else {
                return Err(defect(
                    "a cut of the span had no net, no rung or no section, though one is built at every cut",
                ));
            };
            let [f1, f2] = &seg.feet;
            // the section's faces: the whole net from foot 1 to foot 2, or a face per half,
            // split on the middle column (the ridge, their shared edge), each with its own
            // (net, first side, other side, half)
            let middle;
            let pieces = if let BeadFace::Halves(_) = bead {
                let ([n1, n2], ridge) = split_halves(&seg.face)?;
                middle = ridge;
                vec![(n1, f1, &middle, Some(0)), (n2, &middle, f2, Some(1))]
            } else {
                vec![(seg.face.clone(), f1, f2, None)]
            };
            for (net, from, to, half) in pieces {
                // a section's curves on this face: all of them, or the half's own
                let on = |s: &Option<Vec<BSplineCurve>>| -> Vec<BSplineCurve> {
                    let curves = s.iter().flatten();
                    match half {
                        Some(i) => curves.skip(i).take(1).cloned().collect(),
                        None => curves.cloned().collect(),
                    }
                };
                // its first side along, the far section, its other side back, the near section
                // (a tip's section is its point: left out)
                let mut lp = vec![same(from)];
                lp.extend(on(sb).iter().map(same));
                lp.push(opposite(to));
                lp.extend(on(sa).iter().rev().map(opposite));
                let face = face_of_loop(k, body, Surface::from(net), lp)?;
                made.push(SectionFace {
                    face,
                    interval: [a, b],
                    ramp,
                    half,
                });
            }
            // the strips: the root along, the far rung out, the foot back, the near rung in
            for (i, (side, foot)) in self.sides.iter().zip([f1, f2]).enumerate() {
                let Some(&start) = seg.start_uv.get(i) else {
                    continue;
                };
                let near = ra.as_ref().and_then(|r| r.get(i));
                let far = rb.as_ref().and_then(|r| r.get(i));
                let mut lp = vec![same(&seg.root)];
                lp.extend(far.map(same));
                lp.push(opposite(foot));
                lp.extend(near.map(opposite));
                strip_face(k, body, side.surface.clone(), lp, start)?;
            }
        }
        // the square end caps of an open span, in the stations' planes, where asked
        if !ring {
            for ((end, t), capped) in [(0_usize, lo), (stops.len() - 1, hi)].into_iter().zip(caps) {
                if !capped {
                    continue;
                }
                let (Some(Some([r1, r2])), Some(Some(section))) =
                    (rungs.get(end), sections.get(end))
                else {
                    continue;
                };
                let (root, tangent) = self.root_at(k, t)?;
                let plane = Surface::from(Plane::from_normal(root, tangent));
                // (a face of two halves' section is two curves, the cap a vertex at the middle)
                let mut lp = vec![same(r1)];
                lp.extend(section.iter().map(same));
                lp.push(opposite(r2));
                face_of_loop(k, body, plane, lp)?;
            }
        }
        Ok(made)
    }

    /// Whether every span of `within` (the weld's spans as leader parameters) is long enough
    /// for its shaped ends with the face `face`, with the shapes the build gives each span
    /// ([`FootBlend::span_shapes`]: none where two spans meet across a closed joint's seam or
    /// at a corner, none on the whole of a closed joint). A refusal for a sagitta too large names a fit
    /// whose retry is built at that sagitta; an end's zone depends on the sagitta (a taper's is
    /// the bead's height, a rounded end's its reach), so the fit is checked here before it is
    /// named (#23931).
    ///
    /// # Errors
    ///
    /// Native invalid input for a span shorter than its ends' zones with `face`; those of
    /// the lengths and the end sections.
    pub fn ends_fit(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
        within: &[[f64; 2]],
        ends: [BeadEnd; 2],
    ) -> Result<()> {
        if ends == [BeadEnd::Square; 2] {
            return Ok(());
        }
        let face = face.into();
        for (j, &span) in within.iter().enumerate() {
            let shapes = self.span_shapes(within, j, ends);
            if !self.cuts(span).1 {
                self.span_segments(k, legs, face, span, shapes)?;
            }
        }
        Ok(())
    }

    /// An open span's segments `(from, to, leg law)` in order: a shaped end's zone at each end
    /// that has one ([`FootRamp`], its length by arc length: the bead's height for a taper, its
    /// reach for a rounded end, both read at that end's whole section), and the rest between.
    ///
    /// # Errors
    ///
    /// Native invalid input for a span shorter than its ends' zones; those of the lengths and
    /// the end sections.
    fn span_segments(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        face: BeadFace,
        span: [f64; 2],
        ends: [BeadEnd; 2],
    ) -> Result<Vec<(f64, f64, Option<FootRamp>)>> {
        let [lo, hi] = span;
        if ends == [BeadEnd::Square; 2] {
            return Ok(vec![(lo, hi, None)]);
        }
        let length = self
            .curve
            .length(k, &Extent1d::from_min_max(lo, hi), 1e-12)?;
        let [start, end] = ends;
        let zone = |t: f64, shape: BeadEnd| -> Result<f64> {
            if shape == BeadEnd::Square {
                return Ok(0.0);
            }
            let (height, reach) = self.section_size(k, t, legs, face, span)?;
            Ok(if shape == BeadEnd::Taper {
                height
            } else {
                reach
            })
        };
        let (zs, ze) = (zone(lo, start)?, zone(hi, end)?);
        if zs + ze > length * (1.0 + 1e-12) {
            return Err(SolidError::invalid_input(
                OP,
                "a span shorter than its two ends need (a bead height tapered, a bead reach rounded, at each)",
            ));
        }
        let at = |d: f64| -> Result<f64> {
            if d <= 0.0 {
                return Ok(lo);
            }
            if d >= length {
                return Ok(hi);
            }
            let found = self.curve.find_parameter_at_arc_length(k, lo, d)?;
            if !found.converged || found.past_end {
                return Err(defect(
                    "the arc-length search along the leader did not converge or ran past its end for a length inside the span",
                ));
            }
            Ok(found.end_param.max(lo).min(hi))
        };
        let (m0, m1) = (at(zs)?, at(length - ze)?);
        let mut out = Vec::with_capacity(3);
        if start != BeadEnd::Square {
            out.push((
                lo,
                m0,
                Some(FootRamp {
                    full: m0,
                    tip: lo,
                    shape: start,
                }),
            ));
        }
        if m1 - m0 > 1e-9 * (hi - lo) {
            out.push((m0, m1, None));
        }
        if end != BeadEnd::Square {
            out.push((
                m1,
                hi,
                Some(FootRamp {
                    full: m1,
                    tip: hi,
                    shape: end,
                }),
            ));
        }
        Ok(out)
    }

    /// How high the whole section at `t` stands from the root (square to the
    /// chord between the feet) and how far it reaches from it: the most over 65 points of the section
    /// (sampled; it sets a zone's length, not a bound).
    ///
    /// # Errors
    ///
    /// The refusals of the station; those of the section.
    fn section_size(
        &self,
        k: &Kernel,
        t: f64,
        legs: [f64; 2],
        face: BeadFace,
        span: [f64; 2],
    ) -> Result<(f64, f64)> {
        let ((row, weights), s) = match self.section_rows(k, t, legs, face, None, None)? {
            Ok(made) => made,
            Err(miss) => return Err(self.refusal(k, miss, &[span], legs)?),
        };
        let section = section_curve(&row, &weights, face)?;
        let [a, b] = s.feet;
        let chord = (b - a).unitize()?;
        let middle = (a + (b - a) * 0.5) - s.root;
        let up = (middle - chord * middle.dot(chord)).unitize()?;
        let (mut height, mut reach) = (0.0_f64, 0.0_f64);
        for i in 0..=64 {
            let p = section.evaluate_point(f64::from(i) / 64.0)?;
            height = height.max((p - s.root).dot(up));
            reach = reach.max(p.distance(s.root));
        }
        Ok((height, reach))
    }

    /// Gives each of the section faces `made` of `body` its definition: this blend with the
    /// weld `weld`, over the face's piece of the leader.
    ///
    /// # Errors
    ///
    /// A defect for a face with no surface; those of the face lookups.
    pub fn define_faces(
        &self,
        body: &mut Brep,
        made: &[SectionFace],
        weld: &BeadWeld,
    ) -> Result<()> {
        let [s1, s2] = &self.sides;
        for m in made {
            let definition = FootBlendDefinition {
                supports: [s1.surface.clone(), s2.surface.clone()],
                sides: [s1.side, s2.side],
                leader: self.leader.clone(),
                interval: m.interval,
                legs: weld.legs,
                face: weld.face,
                spans: weld.spans.clone(),
                ends: weld.ends,
                ramp: m.ramp,
                half: m.half,
                tol: weld.tol,
                motions: Vec::new(),
            };
            body.face_mut(m.face)?
                .surface
                .as_mut()
                .ok_or_else(|| {
                    defect("a bead face just made on its foot-blend surface had no surface")
                })?
                .set_foot_blend_definition(definition);
        }
        Ok(())
    }

    /// The section between the feet at the leader's parameter `t` (the chord, the arc, or two
    /// halves; `face` as [`Self::section_face`] takes it),
    /// its feet a search's there, not a proof's pieces': the end section an outside corner's
    /// wrap-around turns (`weld_bead`'s corners), beside a bead whose own end is cut from
    /// its proved feet ([`FootBlend::cut_curves`]). Two halves give one curve with a kink at
    /// its middle knot (the bead's faces split there, [`FootBlend::add_span_capped`]): not a
    /// valid single edge of a body; [`Self::end_section_curves`] gives a curve per half. A caller
    /// that needs the section from foot 2 to foot 1 (a joint whose supports come the other way
    /// round) reverses the built curve geometrically, which keeps each half at its own foot.
    ///
    /// # Errors
    ///
    /// The refusals of [`Self::station`]; those of the curve. The sagitta is not read
    /// against its bound here ([`FootBlend::section_rows`]).
    pub fn end_section(
        &self,
        k: &Kernel,
        t: f64,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
    ) -> Result<BSplineCurve> {
        let face = face.into();
        let (row, weights) = self.end_rows(k, t, legs, face)?;
        section_curve(&row, &weights, face)
    }

    /// [`Self::end_section`] as the curves of its faces ([`section_curves`]): one for the chord
    /// or an arc; a curve each for two halves, foot 1's first, the kink between them a vertex,
    /// for a caller that builds edges or faces from the section.
    ///
    /// # Errors
    ///
    /// Those of [`Self::end_section`].
    pub fn end_section_curves(
        &self,
        k: &Kernel,
        t: f64,
        legs: [f64; 2],
        face: impl Into<BeadFace>,
    ) -> Result<Vec<BSplineCurve>> {
        let face = face.into();
        let (row, weights) = self.end_rows(k, t, legs, face)?;
        section_curves(&row, &weights, face)
    }

    /// The rows and weights of [`Self::end_section`].
    fn end_rows(&self, k: &Kernel, t: f64, legs: [f64; 2], face: BeadFace) -> Result<SectionRow> {
        match self.section_rows(k, t, legs, face, None, None)? {
            Ok((section, _)) => Ok(section),
            Err(miss) => {
                let whole = [[self.interval.min(), self.interval.max()]];
                Err(self.refusal(k, miss, &whole, legs)?)
            }
        }
    }

    /// At the leader's parameter `t`: each support's rung (its section by the station's plane
    /// from the root to its foot, through points at shares of the leg, exact in that plane)
    /// and the section between the feet as its curves ([`section_curves`]: the chord, or the
    /// arc as a rational quadratic with [`BeadArc::rows`]' points and weights; or two halves,
    /// a curve each, foot 1's first).
    ///
    /// [`BeadArc::rows`]: crate::surface::procedural_blend::bead::BeadArc::rows
    ///
    /// # Errors
    ///
    /// The refusals of [`Self::station`]; those of the curves. The sagitta is not read
    /// against its bound here ([`FootBlend::section_rows`]).
    fn cut_curves(
        &self,
        k: &Kernel,
        t: f64,
        legs: [f64; 2],
        face: BeadFace,
        within: &[[f64; 2]],
        proved: ProvedFeet<'_>,
    ) -> Result<(BSplineCurve, BSplineCurve, Vec<BSplineCurve>)> {
        let made = self.section_rows(k, t, legs, face, None, Some(proved))?;
        let ((row, weights), full) = match made {
            Ok(made) => made,
            Err(miss) => return Err(self.refusal(k, miss, within, legs)?),
        };
        let rung = |points: &[Point3]| {
            BSplineCurve::create_interpolating_curve_with_params(
                crate::nurbs::crv_fit::p1::ParamMethod::ChordLength,
                3,
                3,
                points,
                &[],
                None,
                false,
                None,
            )
        };
        // the rungs through feet at shares of the leg, exact at those points; between them
        // the cubic is checked against its support and the shares doubled until it holds
        let mut count = RUNG_POINTS;
        let (r1, r2) = loop {
            let mut rung_points: [Vec<Point3>; 2] = [vec![full.root], vec![full.root]];
            for i in 1..=count {
                let share = i as f64 / count as f64;
                let scaled = legs.map(|z| z * share);
                let s = self.station(k, t, scaled, Some(&full))?;
                for (points, foot) in rung_points.iter_mut().zip(s.feet) {
                    points.push(foot);
                }
            }
            let [p1, p2] = &rung_points;
            let (r1, r2) = (rung(p1)?, rung(p2)?);
            let mut worst = 0.0_f64;
            for (r, side) in [&r1, &r2].into_iter().zip(&self.sides) {
                worst = worst.max(rung_off_support(k, r, &side.surface, 2 * count)?);
            }
            if worst <= WELD_FIT_TOLERANCE {
                break (r1, r2);
            }
            if count >= RUNG_POINTS_CAP {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::SkinPastStationCap {
                        asked: WELD_FIT_TOLERANCE,
                        reached: worst,
                        stations: count,
                        rounds: 0,
                    },
                ));
            }
            count *= 2;
        };
        Ok((r1, r2, section_curves(&row, &weights, face)?))
    }
}

/// A station's section as a curve from foot 1 to foot 2: the chord (a flat face), or the arc
/// as a rational quadratic with [`BeadArc::rows`]' points and weights, or two halves as two
/// rational quadratic pieces on the same knots ([`half_rows`]).
///
/// [`BeadArc::rows`]: crate::surface::procedural_blend::bead::BeadArc::rows
/// [`half_rows`]: crate::surface::procedural_blend::bead::half_rows
///
/// # Errors
///
/// Those of the curve.
fn section_curve(row: &[Point3], weights: &[f64], face: BeadFace) -> Result<BSplineCurve> {
    use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
    let (degree, mults, knots): (usize, &[usize], &[f64]) = if is_chord(face) {
        (1, &[2, 2], &[0.0, 1.0])
    } else {
        (2, &[3, 2, 3], &[0.0, 0.5, 1.0])
    };
    BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree,
        control_points: row,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: mults,
        knots,
        knot_type: KnotType::Unspecified,
        weights: if is_chord(face) { None } else { Some(weights) },
        trim: None,
    })
}

/// A station's section as the curves of its faces: one ([`section_curve`]) for the chord or an
/// arc; for two halves ([`BeadFace::Halves`]) a rational quadratic each, foot 1 to the middle
/// over the rows `0..=2` and the middle to foot 2 over `2..=4`, as the halves' faces are made
/// ([`split_halves`]): each half its own edge, the kink between them a vertex.
///
/// # Errors
///
/// A defect for rows of a face of two halves that are not five; those of the curves.
fn section_curves(row: &[Point3], weights: &[f64], face: BeadFace) -> Result<Vec<BSplineCurve>> {
    use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
    if !matches!(face, BeadFace::Halves(_)) {
        return Ok(vec![section_curve(row, weights, face)?]);
    }
    let mut curves = Vec::with_capacity(2);
    for first in [0, 2] {
        let (Some(points), Some(w)) = (row.get(first..first + 3), weights.get(first..first + 3))
        else {
            return Err(defect(
                "a section of two halves had fewer than five rows or weights, though its rows are made five",
            ));
        };
        curves.push(BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(w),
            trim: None,
        })?);
    }
    Ok(curves)
}

/// Whether `face` is the chord: an arc at sagitta 0, whose net is the two feet's columns. A face
/// of two halves always has five, flat halves included, so it always splits into its halves.
fn is_chord(face: BeadFace) -> bool {
    matches!(face, BeadFace::Arc(sagitta) if sagitta == 0.0)
}

/// The two halves' nets of a section net of two halves ([`BeadFace::Halves`]: five columns
/// across, two rational quadratic pieces meeting at the middle column on a knot of full
/// multiplicity), each the net's own piece, exactly (its three columns, `v` over `0..1` across
/// the half: foot 1 to the middle, the middle to foot 2), and the middle column's curve, the
/// edge they share (the ridge): the same numbers in all three, so the halves meet on it.
///
/// # Errors
///
/// A defect for a net that is not five columns of degree 2 on the knots `0, 0.5, 1` of
/// multiplicities 3, 2, 3; those of the nets and the curve.
fn split_halves(net: &BSplineSurface) -> Result<([BSplineSurface; 2], BSplineCurve)> {
    use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
    use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
    const ACROSS: usize = 5;
    let c = net.canonical()?;
    let count = c.control_points.len();
    let rational = c.weights.len() == count;
    if c.v_degree != 2
        || c.v_knots != [0.0, 0.5, 1.0]
        || c.v_multiplicities != [3, 2, 3]
        || count == 0
        || count % ACROSS != 0
        || !(rational || c.weights.is_empty())
    {
        return Err(defect(
            "a section net of two halves was not five columns of degree 2 on the knots 0, 0.5 and 1, though it is made so",
        ));
    }
    let weight = |k: usize| {
        if rational {
            c.weights.get(k).copied()
        } else {
            Some(1.0)
        }
    };
    let column = |j: usize| -> Result<(Vec<Point3>, Vec<f64>)> {
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for i in 0..count / ACROSS {
            let k = i * ACROSS + j;
            let (Some(&p), Some(w)) = (c.control_points.get(k), weight(k)) else {
                return Err(defect(
                    "a section net's control point or weight was missing inside its own count",
                ));
            };
            points.push(p);
            weights.push(w);
        }
        Ok((points, weights))
    };
    let columns = (0..ACROSS).map(column).collect::<Result<Vec<_>>>()?;
    let half = |first: usize| -> Result<BSplineSurface> {
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for i in 0..count / ACROSS {
            for j in first..first + 3 {
                let (Some(p), Some(w)) = (
                    columns.get(j).and_then(|c| c.0.get(i)),
                    columns.get(j).and_then(|c| c.1.get(i)),
                ) else {
                    return Err(defect("a section net's column was shorter than its count"));
                };
                points.push(*p);
                weights.push(*w);
            }
        }
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: c.u_degree,
            v_degree: 2,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &c.u_multiplicities,
            v_multiplicities: &[3, 3],
            u_knots: &c.u_knots,
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            uv_domain: None,
        })
    };
    let Some((mid_points, mid_weights)) = columns.get(2) else {
        return Err(defect("a section net of two halves had no middle column"));
    };
    let middle = BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: c.u_degree,
        control_points: mid_points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &c.u_multiplicities,
        knots: &c.u_knots,
        knot_type: KnotType::Unspecified,
        weights: Some(mid_weights),
        trim: None,
    })?;
    Ok(([half(0)?, half(2)?], middle))
}

/// The largest distance from `rung` to `surface` at `samples` points spread evenly over the
/// rung's parameters, ends excluded (they are the root and the foot, on the support).
///
/// # Errors
///
/// A defect where a sample does not drop onto the support; those of the evaluations.
fn rung_off_support(
    k: &Kernel,
    rung: &BSplineCurve,
    surface: &Surface,
    samples: usize,
) -> Result<f64> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let ivl = rung.natural_interval();
    let mut worst = 0.0_f64;
    let mut near = None;
    for i in 1..samples {
        let p = rung.evaluate_point(ivl.evaluate(i as f64 / samples as f64))?;
        let uv = dropped(k, surface, &domain, p, near)?
            .ok_or_else(|| defect("dropping a point of a rung onto its support found no parameter, though the rung's ends are feet on that support"))?;
        let on = surface
            .evaluate(k, uv, 0, 0, EvaluateFlags::default())?
            .first()
            .and_then(|r| r.first())
            .copied()
            .ok_or_else(|| defect("evaluating the support's surface at a parameter of its domain returned no point"))?;
        worst = worst.max(p.distance(on));
        near = Some(uv);
    }
    Ok(worst)
}

/// A strip's face on its support `surface` (a face of the part's, continued): the loop `lp`
/// as [`crate::blend::fillet_cliff_overflow::face_of_loop`] makes it, but over the strip's own
/// parameter domain. The loop's samples are dropped each near the one before, from `start`
/// (the root's parameters at the loop's start), with the jumps of a periodic support's
/// period taken out, so a strip whose edge lies on the support's seam (a joint's vertex on a
/// tube's seam) has its parameters on one side of it: the face's domain is the samples' box
/// in a periodic direction (the natural domain otherwise, or where the box spans a period).
///
/// A strip that crosses the support's seam (its box does not fit in the natural domain
/// however it is moved by whole periods: a strip whose end runs across the seam at a slant)
/// is built on the support turned about its own axis so that its seam lies in the middle of
/// the strip's gap ([`seam_into_widest_gap`]): the same surface, its parameter starting
/// elsewhere, and the strip's samples taken again on it (#24180 W80). A support of a kind that
/// cannot be turned so keeps the natural domain, as before.
///
/// # Errors
///
/// A defect where a sample does not drop onto the support; those of the samples, of the
/// turn and of the face construction.
///
/// [`seam_into_widest_gap`]: crate::surface::step_seam::seam_into_widest_gap
fn strip_face(
    k: &mut Kernel,
    body: &mut Brep,
    surface: Surface,
    lp: Vec<crate::blend::fillet_cliff_overflow::LoopCurve>,
    start: Point2,
) -> Result<FaceId> {
    let (mut uvs, mut domain, across) = strip_samples(k, &surface, &lp, Some(start))?;
    let mut surface = surface;
    if across {
        if let Some(turned) = seam_away(k, &surface, &lp)? {
            let (again, over, still) = strip_samples(k, &turned, &lp, None)?;
            if !still {
                (uvs, domain, surface) = (again, over, turned);
            }
        }
    }
    // the turn by the samples' winding and the face construction: `face_of_loop`'s
    crate::blend::fillet_cliff_overflow::face_over_uv_loop(k, body, surface, lp, &uvs, &domain)?
        .ok_or_else(|| defect("making a bead face from its boundary curves returned no face, though the call succeeded"))
}

/// The samples of the loop `lp` on `surface` that [`strip_face`] builds the strip's face
/// from, dropped each near the one before from `start` (the first one dropped with no guess
/// where none is given), with a periodic direction's jumps taken out; the strip's own domain;
/// and whether the samples cross the seam in a periodic direction (their box does not fit in
/// the natural domain, which is then the domain there).
///
/// # Errors
///
/// A defect where a sample does not drop onto the support; those of the samples.
fn strip_samples(
    k: &Kernel,
    surface: &Surface,
    lp: &[crate::blend::fillet_cliff_overflow::LoopCurve],
    start: Option<Point2>,
) -> Result<(Vec<Point2>, Extent2d, bool)> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    let (lo, hi) = (natural.min(), natural.max());
    let periods = [
        surface
            .is_periodic(k, &natural, SurfParamType::U)?
            .then_some(hi.x - lo.x),
        surface
            .is_periodic(k, &natural, SurfParamType::V)?
            .then_some(hi.y - lo.y),
    ];
    let [pu, pv] = periods;
    let wrap = |x: f64, from: f64, period: Option<f64>| match period {
        Some(p) if p > 0.0 => from + (x - from).rem_euclid(p),
        _ => x,
    };
    let unwrap = |x: f64, near: f64, period: Option<f64>| match period {
        Some(p) if p > 0.0 => x + p * ((near - x) / p).round(),
        _ => x,
    };
    let mut uvs: Vec<Point2> = Vec::new();
    let mut prev = start;
    for c in lp {
        let ivl = c.curve.natural_interval();
        let mut along = Vec::with_capacity(9);
        for i in 0..=8 {
            along.push(
                c.curve
                    .evaluate_point(k, ivl.evaluate(f64::from(i) / 8.0))?,
            );
        }
        if c.orient == OrientType::Opposite {
            along.reverse();
        }
        let count = along.len().saturating_sub(1);
        for &p in along.iter().take(count) {
            let guess = prev.map(|q| Point2::new(wrap(q.x, lo.x, pu), wrap(q.y, lo.y, pv)));
            let Some(uv) = dropped(k, surface, &natural, p, guess)? else {
                return Err(defect(
                    "dropping a point of a bead face's boundary curve onto that face's surface found no parameter, though the curve was built on it",
                ));
            };
            let uv = match prev {
                Some(q) => Point2::new(unwrap(uv.x, q.x, pu), unwrap(uv.y, q.y, pv)),
                None => uv,
            };
            uvs.push(uv);
            prev = Some(uv);
        }
    }
    // the strip's own domain in a periodic direction: its samples' box moved by whole periods
    // into the natural domain, a little wider, inside it; the natural domain where the box
    // does not fit in it (a strip across the seam), told as such
    let span = |get: fn(&Point2) -> f64, period: Option<f64>, (nlo, nhi): (f64, f64)| {
        let (mut a, mut b) = (f64::INFINITY, f64::NEG_INFINITY);
        for uv in &uvs {
            a = a.min(get(uv));
            b = b.max(get(uv));
        }
        match period {
            Some(p) if p > 0.0 && b - a < p => {
                // a billionth of the period, twice: a box that starts on the natural domain's
                // start to rounding is not moved a whole period down, and one that ends on its
                // end to rounding still fits. Far above the samples' rounding (about 1e-16 of
                // the period), far below any strip's width
                let shift = -p * ((a - nlo) / p + 1e-9).floor();
                let (a, b) = (a + shift, b + shift);
                let slack = 1e-9 * p;
                if a < nlo - slack || b > nhi + slack {
                    return ((nlo, nhi), true);
                }
                // a twentieth of the period's free part on each side keeps the strip's
                // boundary off the edge of its own domain; the two margins together take a
                // tenth of the free part, so they never meet round the period. Chosen, not
                // derived
                let m = 0.05 * (p - (b - a));
                (((a - m).max(nlo), (b + m).min(nhi)), false)
            }
            _ => ((nlo, nhi), false),
        }
    };
    let ((u0, u1), across_u) = span(|uv| uv.x, pu, (lo.x, hi.x));
    let ((v0, v1), across_v) = span(|uv| uv.y, pv, (lo.y, hi.y));
    let domain = Extent2d::from_bounds(u0, v0, u1, v1);
    Ok((uvs, domain, across_u || across_v))
}

/// `surface` turned about its own axis so that its seam lies in the middle of the gap the
/// loop `lp` leaves round it ([`seam_into_widest_gap`], to the weld's fit tolerance, which
/// the loop's fitted curves keep to the surface), or `None` where it does not move (no gap)
/// or the surface is of a kind that is not turned so (not closed about an axis).
///
/// # Errors
///
/// Those of the turn other than its refusal of the surface or of the loop.
///
/// [`seam_into_widest_gap`]: crate::surface::step_seam::seam_into_widest_gap
fn seam_away(
    k: &Kernel,
    surface: &Surface,
    lp: &[crate::blend::fillet_cliff_overflow::LoopCurve],
) -> Result<Option<Surface>> {
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::surface::step_seam::seam_into_widest_gap;
    use crate::surface::step_window::BoundaryEdge;
    let edges: Vec<BoundaryEdge<'_>> = lp
        .iter()
        .map(|c| BoundaryEdge {
            curve: &c.curve,
            interval: c.curve.natural_interval(),
            forward: c.orient != OrientType::Opposite,
        })
        .collect();
    match seam_into_widest_gap(k, surface, &[edges], &[], None, WELD_FIT_TOLERANCE) {
        Ok(placed) => Ok(placed.u.angle.map(|_| placed.surface)),
        Err(SolidError::InvalidInput { .. } | SolidError::Unsupported { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Closes the weld bead faces added to `body` ([`FootBlend::add_span`]): stitched within
/// `tol` (or the body's own tolerance, if larger) into closed shells, oriented as a solid, and
/// its geometry named by its own topology, a body of its own.
///
/// # Errors
///
/// A defect ([`BlendFailure::Defect`]) where the faces do not close into a manifold
/// solid; those of the stitching and the orientation.
pub fn close_bead_body(k: &mut Kernel, body: &mut Brep, tol: f64) -> Result<()> {
    use crate::topology::brep::p3::{orient_trimmed_surfaces, with_kernel_callbacks};
    use crate::topology::topology_traverser::Marks;
    let tolerance = body.tolerance().max(tol);
    // (T349: the bead's new trims are proved closing at the largest gap, about a second each
    // otherwise: `Caches::close_trim_proofs_at_largest_gap`)
    let stitched = k.with_trim_proofs_closed_at_largest_gap(|k| {
        crate::topology::brep::p4::stitch_faces(k, body, tolerance, None, false)
    })?;
    let mut open = stitched.lamina_edges != 0;
    if !open {
        let oriented = with_kernel_callbacks(k, body, |k, b, env| {
            let mut marks = Marks::default();
            orient_trimmed_surfaces(k, b, env, &mut marks, true, false, None)
        })?;
        open = oriented.maybe_not_closed_solid;
    }
    if open || !crate::topology::brep::p2::is_manifold_solid(body)? {
        // the faces are the bead's own, made to meet: their not closing is the kernel's fault
        return Err(defect(
            "the bead's own faces, made to meet, did not close into a manifold solid",
        ));
    }
    // The section face is fitted to `tol` at samples, so its edges carry about `tol` (a little
    // past it between the samples); a body's edge must stay below 1000 times the body's
    // tolerance (check_brep, test 59). The body's tolerance is raised to a thousandth of its
    // widest edge's, with 1 % room (and every smaller face, edge and vertex tolerance with
    // it), so each of its edges is an edge of a valid body.
    let mut widest = tolerance;
    for &e in body.edge_list() {
        widest = widest.max(body.edge(e)?.tolerance);
    }
    crate::topology::brep::p2::set_tolerance(k, body, widest * 1.01 / 1000.0, true, true)?;
    body.use_arena_naming()
}

/// What a weld asks of its foot blend beside the supports and leader: the legs, the face,
/// the spans (pieces of the leader's parameter, ascending, apart) with the end shape at the
/// start and the end of each, and the fit tolerance.
#[derive(Debug, Clone, PartialEq)]
pub struct BeadWeld {
    /// The legs on support 1 and support 2.
    pub legs: [f64; 2],
    /// The face: one arc at its height over the chord (`> 0` convex, `< 0` concave, `0` the
    /// chord), or two halves, each at its own height over its half-chord.
    pub face: BeadFace,
    /// The spans, as the leader's parameters.
    pub spans: Vec<[f64; 2]>,
    /// The end shape at each span's start and end.
    pub ends: [BeadEnd; 2],
    /// The fit tolerance ([`WELD_FIT_TOLERANCE`]).
    pub tol: f64,
}

/// A shaped end's leg law (#15129): over the leader's parameters from `full` (the whole
/// section) to `tip` (the root alone), the legs and the sagitta are the weld's times
/// [`FootRamp::share`]. `x`, the fraction of the zone's parameters from the tip, runs from 0 at
/// the tip to 1 at `full`; a taper's share is `x`, a rounded end's `sin(theta)` with
/// `x = 1 - cos(theta)`. The zone is set by arc length where the bead is made (a taper's as
/// long as the bead is high, a rounded end's one bead reach), and kept as these parameters.
/// The zone's net runs over its piece, in the leader's parameter for a taper and evenly in the
/// angle for a rounded end ([`FootRamp::station_of`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootRamp {
    /// Where the whole section stands: the zone's other end from the tip.
    pub full: f64,
    /// Where the bead ends in a point on the root.
    pub tip: f64,
    /// The shape: [`BeadEnd::Taper`] or [`BeadEnd::Round`].
    pub shape: BeadEnd,
}

impl FootRamp {
    /// The fraction of the zone's parameters from the tip to `t`, clamped to `0..=1`.
    fn x(&self, t: f64) -> f64 {
        let length = self.full - self.tip;
        if length == 0.0 {
            return 1.0;
        }
        ((t - self.tip) / length).clamp(0.0, 1.0)
    }

    /// The share of the weld's legs and sagitta at the leader's parameter `t`: 0 at the tip, 1
    /// at `full` and past it.
    #[must_use]
    pub fn share(&self, t: f64) -> f64 {
        let x = self.x(t);
        match self.shape {
            BeadEnd::Square => 1.0,
            BeadEnd::Taper => x,
            BeadEnd::Round => (x * (2.0 - x)).max(0.0).sqrt(),
        }
    }

    /// The leader's parameter where the zone's net stands at its own parameter `u` (over the
    /// zone's piece): `u` itself for a taper; for a rounded end the net runs evenly in the
    /// angle, `u` from the tip at `theta = (pi / 2) (u - tip) / (full - tip)`, so its curves
    /// follow `sin(theta)` and `1 - cos(theta)`, smooth to the tip (in the leader's parameter
    /// the toe would move as the square root of the distance from it).
    #[must_use]
    pub fn station_of(&self, u: f64) -> f64 {
        let length = self.full - self.tip;
        if self.shape != BeadEnd::Round || length == 0.0 {
            return u;
        }
        let s = ((u - self.tip) / length).clamp(0.0, 1.0);
        if s >= 1.0 {
            return self.full;
        }
        if s <= 0.0 {
            return self.tip;
        }
        self.tip + length * (1.0 - det::cos(0.5 * core::f64::consts::PI * s))
    }

    /// The zone's `n + 1` stations `(u, t)`, ascending: the net's parameter evenly over the
    /// piece, the leader's where it stands ([`Self::station_of`]).
    fn stations(&self, n: usize) -> Vec<(f64, f64)> {
        let n = n.max(1);
        let [lo, hi] = self.piece();
        (0..=n)
            .map(|i| {
                let u = if i == n {
                    hi
                } else {
                    lo + (hi - lo) * i as f64 / n as f64
                };
                (u, self.station_of(u))
            })
            .collect()
    }

    /// The zone's parameters, ascending.
    fn piece(&self) -> [f64; 2] {
        [self.full.min(self.tip), self.full.max(self.tip)]
    }

    /// The leader's parameter at which the share is `q` (taken between 0 and 1): the inverse
    /// of [`Self::share`].
    fn at_share(&self, q: f64) -> f64 {
        let q = q.clamp(0.0, 1.0);
        let x = match self.shape {
            BeadEnd::Square => 0.0,
            BeadEnd::Taper => q,
            BeadEnd::Round => 1.0 - (1.0 - q * q).max(0.0).sqrt(),
        };
        self.tip + (self.full - self.tip) * x
    }
}

/// The legs along a segment of the leader: the weld's `legs` at every parameter, or in a
/// shaped end's zone (`ramp`) the weld's times the zone's share there ([`FootRamp::share`]).
/// What the feet's proof takes ([`FootBlend::prove_law`]), so a zone is proved by the same
/// proof as the rest of a span.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LegLaw {
    legs: [f64; 2],
    ramp: Option<FootRamp>,
}

impl LegLaw {
    /// The same legs at every parameter.
    const fn whole(legs: [f64; 2]) -> Self {
        Self { legs, ramp: None }
    }

    /// The legs at the leader's parameter `t`.
    fn at(&self, t: f64) -> [f64; 2] {
        match self.ramp {
            Some(r) => {
                let share = r.share(t);
                self.legs.map(|z| z * share)
            }
            None => self.legs,
        }
    }

    /// Whether the legs at `t` are the weld's own: outside a shaped end's zone, or where it starts.
    fn is_whole(&self, t: f64) -> bool {
        self.ramp.is_none_or(|r| r.share(t) >= 1.0)
    }

    /// Support `i`'s leg at `t`, or `None` where `i` is not one of the two.
    fn leg(&self, i: usize, t: f64) -> Option<f64> {
        self.at(t).get(i).copied()
    }

    /// The part of the segment `segment` the feet are proved over: all of it, or of a shaped
    /// end's zone the part from its whole section to where the legs have fallen to
    /// [`PROOF_LEG_SHARE`] of the weld's. Nearer the tip the feet close on the root and the
    /// proof's pieces, a share of the leg, on nothing: that last part of a zone is sampled,
    /// not proved.
    fn proved(&self, segment: [f64; 2]) -> [f64; 2] {
        let Some(r) = self.ramp else {
            return segment;
        };
        let edge = r.at_share(PROOF_LEG_SHARE);
        [r.full.min(edge), r.full.max(edge)]
    }
}

/// A foot blend's section face's definition (#15129), kept on its net: the supports by value
/// and their sides, the leader (the joint edge's curve as its B-spline form) and the face's
/// piece of it, the legs, the bead's face (one arc's sagitta, or two halves'), the weld's spans
/// and end shapes, the face's leg law
/// where it is a shaped end's zone ([`FootRamp`]), the fit tolerance, and the motions the net
/// took since it was made, in order. The net is [`FootBlend::section_face`] of the piece made
/// from these (under its leg law), then each motion; for a face of two halves, the half the
/// face is of that net ([`FootBlendDefinition::half`]). No part is read: the sides stand in for
/// the faces' directions off the edge.
#[derive(Debug, Clone)]
pub struct FootBlendDefinition {
    supports: [Surface; 2],
    sides: [f64; 2],
    leader: BSplineCurve,
    interval: [f64; 2],
    legs: [f64; 2],
    face: BeadFace,
    spans: Vec<[f64; 2]>,
    ends: [BeadEnd; 2],
    ramp: Option<FootRamp>,
    half: Option<usize>,
    tol: f64,
    motions: Vec<Motion>,
}

/// The parts of a [`FootBlendDefinition`], as a record holds them.
#[derive(Debug, Clone)]
pub struct FootBlendParts {
    /// The supports S1, S2.
    pub supports: [Surface; 2],
    /// Each face's side, `+1` or `-1` ([`FootSide::side`]).
    pub sides: [f64; 2],
    /// The leader.
    pub leader: BSplineCurve,
    /// The face's piece of the leader's parameter.
    pub interval: [f64; 2],
    /// The legs.
    pub legs: [f64; 2],
    /// The bead's face: one arc, or two halves.
    pub face: BeadFace,
    /// The weld's spans, as the leader's parameters.
    pub spans: Vec<[f64; 2]>,
    /// The end shape at each span's start and end.
    pub ends: [BeadEnd; 2],
    /// The face's leg law, where it is a shaped end's zone (its piece is the zone).
    pub ramp: Option<FootRamp>,
    /// Which half of a face of two halves the face is ([`SectionFace::half`]); `None` for
    /// one arc's whole section.
    pub half: Option<usize>,
    /// The fit tolerance.
    pub tol: f64,
    /// The motions, in order.
    pub motions: Vec<Motion>,
}

impl FootBlendDefinition {
    /// A definition from its parts, as a record holds them; not checked here: the rebuild
    /// ([`FootBlendDefinition::rebuild`]) refuses what the foot blend refuses, and
    /// [`FootBlendDefinition::recertify`] a net that is not the rebuilt one.
    #[must_use]
    pub fn from_parts(parts: FootBlendParts) -> Self {
        Self {
            supports: parts.supports,
            sides: parts.sides,
            leader: parts.leader,
            interval: parts.interval,
            legs: parts.legs,
            face: parts.face,
            spans: parts.spans,
            ends: parts.ends,
            ramp: parts.ramp,
            half: parts.half,
            tol: parts.tol,
            motions: parts.motions,
        }
    }

    /// The parts, as a record holds them.
    #[must_use]
    pub fn parts(&self) -> FootBlendParts {
        FootBlendParts {
            supports: self.supports.clone(),
            sides: self.sides,
            leader: self.leader.clone(),
            interval: self.interval,
            legs: self.legs,
            face: self.face,
            spans: self.spans.clone(),
            ends: self.ends,
            ramp: self.ramp,
            half: self.half,
            tol: self.tol,
            motions: self.motions.clone(),
        }
    }

    /// Support `i`'s surface (0 or 1), where the bead was made: before its motions
    /// ([`Self::transform`]).
    #[must_use]
    pub fn support(&self, i: usize) -> Option<&Surface> {
        self.supports.get(i)
    }

    /// The legs.
    #[must_use]
    pub const fn legs(&self) -> [f64; 2] {
        self.legs
    }

    /// The sagitta: the arc's, or the first half's of two ([`Self::face`] has both).
    #[must_use]
    pub const fn sagitta(&self) -> f64 {
        match self.face {
            BeadFace::Arc(sagitta) | BeadFace::Halves([sagitta, _]) => sagitta,
        }
    }

    /// The bead's face: one arc, or two halves.
    #[must_use]
    pub const fn face(&self) -> BeadFace {
        self.face
    }

    /// The weld's spans, as the leader's parameters.
    #[must_use]
    pub fn spans(&self) -> &[[f64; 2]] {
        &self.spans
    }

    /// The end shape at each span's start and end.
    #[must_use]
    pub const fn ends(&self) -> [BeadEnd; 2] {
        self.ends
    }

    /// The face's piece of the leader's parameter.
    #[must_use]
    pub const fn interval(&self) -> [f64; 2] {
        self.interval
    }

    /// The face's leg law, where it is a shaped end's zone.
    #[must_use]
    pub const fn ramp(&self) -> Option<FootRamp> {
        self.ramp
    }

    /// Which half of a face of two halves the face is (0: foot 1 to the chord's middle, 1: the
    /// middle to foot 2); `None` for one arc's whole section.
    #[must_use]
    pub const fn half(&self) -> Option<usize> {
        self.half
    }

    /// The net's distance from the definition it states: the fit tolerance, checked at the
    /// midpoints between the stations when the net was made (sampled, not proved: the
    /// certificate follows). In a shaped end's zone it stays a stated bound
    /// ([`Self::is_uncertified`]).
    #[must_use]
    pub const fn bound(&self) -> f64 {
        self.tol
    }

    /// Whether the net's bound is stated, not proved: a shaped end's zone (its leg law,
    /// [`Self::ramp`]), whose net runs through sampled rows nearer the tip than the feet's
    /// proof reaches and is checked against the tolerance at samples only, as a blend built
    /// with "Certify geometry" off is (docs/definitions-and-certificates.md §4.7). Proving it
    /// cost more than the speed rule allows (#26408), so such a face is marked, never
    /// certified: what lists unproved faces lists it.
    #[must_use]
    pub const fn is_uncertified(&self) -> bool {
        self.ramp.is_some()
    }

    /// The foot blend the definition runs on: its leader over the face's piece, its supports
    /// and their sides.
    ///
    /// # Errors
    ///
    /// Native invalid input for a side that is not `+1` or `-1`, or a piece not inside the
    /// leader.
    pub fn blend(&self) -> Result<FootBlend> {
        let [a, b] = self.interval;
        let [s1, s2] = &self.supports;
        FootBlend::from_parts(
            self.leader.clone(),
            Extent1d::from_min_max(a, b),
            [Some(s1.clone()), Some(s2.clone())],
            self.sides,
        )
    }

    /// The net the definition gives: the foot blend's section face over the piece, then each
    /// motion. The sagitta is not read against its bound here: the bead was built below it
    /// over its span ([`FootBlend::add_span`]), whose pieces are not this piece's.
    ///
    /// # Errors
    ///
    /// Native invalid input for numbers the foot blend refuses (a side, a piece outside the
    /// leader, a leg not positive, a tolerance not positive); its refusals; those of the
    /// transforms.
    pub fn rebuild(&self, k: &Kernel) -> Result<BSplineSurface> {
        if !(self.tol.is_finite() && self.tol > 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "a tolerance that is not positive",
            ));
        }
        let [a, b] = self.interval;
        let whole = self
            .blend()?
            .segment(k, self.legs, self.face, self.tol, a, b, self.ramp)?
            .face;
        // a face of two halves is one half's net, each half a face of its own
        let mut net = match (self.face, self.half) {
            (BeadFace::Arc(_), None) => whole,
            (BeadFace::Halves(_), Some(i @ (0 | 1))) => {
                let ([first, second], _) = split_halves(&whole)?;
                if i == 0 {
                    first
                } else {
                    second
                }
            }
            _ => {
                return Err(SolidError::invalid_input(
                    OP,
                    "a face of two halves is half 0 or 1 of them, one arc's the whole",
                ));
            }
        };
        for m in &self.motions {
            net.transform(&m.rotate_n_move, m.scale)?;
        }
        Ok(net)
    }

    /// Checks `net` against this definition. A B-spline net: the rebuilt net
    /// ([`FootBlendDefinition::rebuild`]) is it, in some orientation of the parameter square
    /// (the swap and reversals a face's net takes), the same degrees and knots and its control
    /// points within rounding ([`FootBlendDefinition::allowance`]: the rebuild solves the feet
    /// again, to rounding, and may round differently on another machine). A plane (what a
    /// copy of a flat bead's face is, [`Surface::copy_and_add_analytics`]): the rebuilt net
    /// lies in it, proved ([`FootBlendDefinition::lies_in_plane`]'s test, within the same
    /// allowance). Returns the definition's bound ([`FootBlendDefinition::bound`]): the
    /// net's fit to the true section is the one sampled when it was made, not proved.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming what fails; those of the rebuild.
    pub fn recertify(&self, k: &Kernel, net: &Surface) -> Result<f64> {
        use crate::surface::surface::p2::SurfaceKind;
        let refuse = |why| SolidError::invalid_input(OP_RECERTIFY, why);
        if !matches!(net.kind(), SurfaceKind::BSpline(_) | SurfaceKind::Plane(_)) {
            return Err(refuse(
                "a foot blend's net is a B-spline surface or a plane",
            ));
        }
        let eps = self.allowance();
        // a plane is taken where the net's control points lie within the rounding `eps` of
        // it: that is no proof of a tolerance below `eps` (a leader three kilometres from
        // the origin has a rounding above 0.01)
        if matches!(net.kind(), SurfaceKind::Plane(_)) && eps > self.tol {
            return Err(refuse(
                "a foot blend's plane is checked to a rounding larger than its tolerance",
            ));
        }
        let rebuilt = self.rebuild(k)?;
        match net.kind() {
            SurfaceKind::BSpline(form) => {
                match crate::surface::procedural_blend::corner::net_distance(&rebuilt, form) {
                    Some(d) if d <= eps => Ok(self.tol),
                    _ => Err(refuse("a foot blend's net is not its definition's")),
                }
            }
            SurfaceKind::Plane(plane) if net_in_plane(&rebuilt, plane, eps) => Ok(self.tol),
            _ => Err(refuse(
                "a foot blend's net does not lie in the plane that carries it",
            )),
        }
    }

    /// The rounding [`FootBlendDefinition::recertify`] allows between a net and its rebuild:
    /// `1e-8 (1 + the net's size)`, the size the larger leg plus the largest coordinate of
    /// the leader's point at the piece's start.
    fn allowance(&self) -> f64 {
        let [a, _] = self.interval;
        let [z1, z2] = self.legs;
        let size = z1.max(z2)
            + self
                .leader
                .evaluate_point(a)
                .map_or(0.0, Point3::max_dimension);
        1e-8 * (1.0 + size)
    }

    /// Whether the net this definition gives lies in `plane`, proved, not sampled: the net
    /// rebuilt ([`FootBlendDefinition::rebuild`]) has every control point within
    /// [`FootBlendDefinition::allowance`] of the plane and positive weights, so it lies in
    /// its control points' convex hull and no point of it is farther from the plane. A flat
    /// bead on a straight joint between two planes is such a net. Not where that allowance
    /// is above the definition's own tolerance: the plane would then be taken at a distance
    /// the tolerance does not cover. The test [`FootBlendDefinition::recertify`] runs on a
    /// plane.
    ///
    /// # Errors
    ///
    /// Those of the rebuild: the definition's own refusals, not "not a plane".
    pub fn lies_in_plane(&self, k: &Kernel, plane: &crate::surface::plane::Plane) -> Result<bool> {
        let eps = self.allowance();
        if eps > self.tol {
            return Ok(false);
        }
        let rebuilt = self.rebuild(k)?;
        Ok(net_in_plane(&rebuilt, plane, eps))
    }

    /// Whether the definition follows a motion of its net with the scale `scale`: none, or 1
    /// on every axis within [`crate::math::EFF_ZERO`]. Within, not exactly: `transform_matrix`
    /// passes a rotation's rows' lengths as the scale, and they are 1 to rounding only (it
    /// takes rows square to each other within the same `EFF_ZERO` as no shear). Such a scale
    /// is kept in the motion and replayed on the rebuilt net, so the net is still the
    /// definition's; it moves a leg by less than a millionth of a millionth of itself, far
    /// below the rounding [`FootBlendDefinition::recertify`] allows.
    #[must_use]
    pub fn follows(scale: Option<Vec3>) -> bool {
        scale.is_none_or(|s| {
            [s.x, s.y, s.z]
                .iter()
                .all(|c| (c - 1.0).abs() <= crate::math::EFF_ZERO)
        })
    }

    /// Moves the definition with its net (`Transform`): the motion is kept, to be replayed on
    /// the rebuilt net, as a section blend's is
    /// ([`crate::sweep::section_blend::SectionBlendDefinition::transform`]). The supports and
    /// the leader stay where the bead was made (the rebuild makes the net there, then moves
    /// it), so [`Self::support`] is not the moved face's support.
    ///
    /// # Errors
    ///
    /// Native invalid input for a motion that is not rigid ([`Self::follows`]: a scale other
    /// than 1, a mirror): the legs, the sagitta and the bound would no longer be the net's. A
    /// face does not ask for one
    /// ([`crate::surface::procedural_blend::KeptDefinition::follows`] leaves the definition
    /// behind).
    pub fn transform(
        &mut self,
        rotate_n_move: &crate::geom::axis2_placement::Axis2Placement,
        scale: Option<Vec3>,
    ) -> Result<()> {
        if !Self::follows(scale) {
            return Err(SolidError::invalid_input(
                OP,
                "a weld bead's definition moves only rigidly",
            ));
        }
        self.motions.push(Motion {
            rotate_n_move: *rotate_n_move,
            scale,
        });
        Ok(())
    }
}

/// Whether every control point of `net` lies within `eps` of `plane`, the weights positive:
/// then the net, a convex combination of its control points at every parameter, is within
/// `eps` of the plane everywhere. `false` where the net has no NURBS data, a weight is not
/// positive or the plane has no normal.
fn net_in_plane(net: &BSplineSurface, plane: &crate::surface::plane::Plane, eps: f64) -> bool {
    use crate::nurbs::math::NOW;
    let Some(nurb) = net.gw_nurb() else {
        return false;
    };
    let position = plane.position();
    let origin = position.origin();
    let Ok(normal) = position.z_axis().unitize() else {
        return false;
    };
    nurb.rows().all(|row| {
        row.iter().all(|p| {
            let w = if p.w == NOW { 1.0 } else { p.w };
            // (a NaN is not within)
            w > 0.0
                && (Vec3::new(p.x / w, p.y / w, p.z / w) - origin)
                    .dot(normal)
                    .abs()
                    <= eps
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{
        foot_on_cell, joint_pair_clears, least_bound, on_rim, part_bound, station_distance,
        toe_bound_over, wrapped, ArcBound, BoundPiece, BoundSide, Ft, PiecePath, StripCover,
        StripHit, StripRead,
    };
    use crate::blend::fillet_section::certificate::NurbsCurve;
    use crate::blend::fillet_section::interval::Ivl;
    use crate::blend::fillet_section::series::V3;
    use crate::blend::fillet_section::station::Nurbs;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Point2;
    use crate::math::det;

    /// A pair of the joint's own edge is cleared without the generic proof only where the box of
    /// `e′` over both pieces has a positive product with `e′` over the joint's: on a straight joint
    /// (`m = e′ = x`), and where `e′` turns by less than a right angle over the hull
    /// (`m·e′ ≥ 0.2`); not where the product may be nothing.
    #[test]
    fn a_joint_pair_is_cleared_only_where_the_joint_turns_less_than_a_right_angle() {
        let at = |v: f64| Ivl::new(v, v);
        let x = V3 {
            x: at(1.0),
            y: at(0.0),
            z: at(0.0),
        };
        assert!(joint_pair_clears(x, x));
        let turning = V3 {
            x: Ivl::new(0.2, 1.0),
            y: Ivl::new(0.0, 0.98),
            z: at(0.0),
        };
        assert!(joint_pair_clears(turning, x));
        let across = V3 {
            x: Ivl::new(-0.1, 1.0),
            y: at(1.0),
            z: at(0.0),
        };
        assert!(!joint_pair_clears(across, x));
    }

    /// The distance of a rim's points from their stations is read to second order: a rim of
    /// radius 25 round a joint of radius 20, both `(cos, sin)` of the same angle over a tenth of a
    /// radian, stands 5 off all along, read within a hundredth.
    #[test]
    fn a_round_rim_s_distance_is_read_to_second_order() {
        let turn = Ivl::new(-0.05, 0.05);
        // (cos, sin) times `r` over the tenth, and its two derivatives
        let cos = Ivl::new(1.0 - 0.00125, 1.0);
        let on = |r: f64| {
            let (r, zero) = (Ivl::from(r), Ivl::from(0.0));
            let v = |x: Ivl, y: Ivl| V3 { x, y, z: zero };
            [
                v(r * cos, r * turn),
                v(zero - r * turn, r * cos),
                v(zero - r * cos, zero - r * turn),
            ]
        };
        let [w, _, _] = on(5.0);
        let ([_, c1, c2], [_, e1, e2]) = (on(25.0), on(20.0));
        let at = |x: f64, y: f64| V3 {
            x: Ivl::from(x),
            y: Ivl::from(y),
            z: Ivl::from(0.0),
        };
        let [near, far] =
            station_distance([at(5.0, 0.0), w], [at(0.0, 25.0), c1, c2], [e1, e2], turn);
        assert!(near <= 5.0 && 5.0 <= far, "{near} {far}");
        assert!(far - near < 0.01, "{near} {far}");
    }

    /// The places a strip is told at: pieces whose stations meet are one, named by one proved off;
    /// an opening over a ring's seam is one; a strip read nowhere off is told nowhere.
    #[test]
    fn the_pieces_of_one_opening_are_one_place() {
        use crate::geom::vector3d::Point3;
        let hit = |a: f64, b: f64, x: f64, proved: bool| StripHit {
            ts: Ivl::new(a, b),
            at: Point3::new(x, 0.0, 0.0),
            proved,
            rim: None,
        };
        let read = StripRead {
            hits: vec![
                hit(0.52, 0.53, 4.0, true),
                hit(0.2, 0.2, 1.0, false),
                hit(0.2, 0.21, 2.0, true),
                hit(0.0, 0.05, 7.0, true),
                hit(0.96, 1.0, 8.0, true),
                hit(0.5, 0.52, 3.0, true),
            ],
            margin: 1e-4,
            ..StripRead::default()
        };
        let xs = |ring| read.places(ring).iter().map(|p| p.x).collect::<Vec<_>>();
        assert_eq!(xs(None), [7.0, 2.0, 3.0, 8.0]);
        assert_eq!(xs(Some([0.0, 1.0])), [7.0, 2.0, 3.0]);
        assert!(StripRead::default().places(None).is_empty());
    }

    /// The strip's enclosure clears an edge's points only where they lie farther than the pad
    /// (the edge's and the face's tolerances) and the form's distance from the support
    /// outside every box over their stations, and never where no box is over them: one box
    /// `[0, 1]^3` over the stations `[0, 1]`, pad `1e-3`, a point past its face at `x = 1`.
    #[test]
    fn the_strip_s_enclosure_clears_a_point_only_past_the_pad() {
        let unit = Ivl::new(0.0, 1.0);
        let cover = |widen: f64| StripCover {
            boxes: vec![(
                [0.0, 1.0],
                V3 {
                    x: unit,
                    y: unit,
                    z: unit,
                },
            )],
            widen,
        };
        let at = |x: f64| V3 {
            x: Ivl::new(x, x),
            y: Ivl::new(0.5, 0.5),
            z: Ivl::new(0.5, 0.5),
        };
        let (pad, ts) = (1e-3, Ivl::new(0.25, 0.5));
        assert!(
            !cover(0.0).clears(at(1.0 + 0.5 * pad), ts, pad),
            "within the pad"
        );
        assert!(
            cover(0.0).clears(at(1.0 + 2.0 * pad), ts, pad),
            "past the pad"
        );
        assert!(
            !cover(0.0).clears(at(1.0 + 2.0 * pad), ts, 3.0 * pad),
            "a wider pad"
        );
        assert!(
            !cover(2.0 * pad).clears(at(1.0 + 2.0 * pad), ts, pad),
            "the form's distance"
        );
        assert!(
            !cover(0.0).clears(at(5.0), Ivl::new(2.0, 3.0), pad),
            "no box over the stations"
        );
        assert!(
            !cover(0.0).clears(at(5.0), ts, f64::NAN),
            "a pad not finite"
        );
        assert!(!cover(0.0).clears(at(5.0), ts, -pad), "a negative pad");
    }

    /// A Newton that stops past a periodic direction's seam has not met the face's end; past
    /// a bounded direction's end (or on it) it has. A foot past the seam is moved into the
    /// domain by whole periods; a bounded direction is left as it is.
    #[test]
    fn a_periodic_seam_is_no_rim_and_a_foot_past_it_is_wrapped() {
        let tau = core::f64::consts::TAU;
        let domain = Extent2d::from_bounds(0.0, -1.0, tau, 1.0);
        let periodic_u = [Some(tau), None];
        assert!(!on_rim(&domain, periodic_u, Point2::new(tau + 0.3, 0.0)));
        assert!(!on_rim(&domain, periodic_u, Point2::new(0.0, 0.0)));
        assert!(on_rim(&domain, periodic_u, Point2::new(1.0, 1.0)));
        assert!(on_rim(&domain, periodic_u, Point2::new(1.0, -1.5)));
        assert!(on_rim(&domain, [None, None], Point2::new(tau + 0.3, 0.0)));
        let w = wrapped(&domain, periodic_u, Point2::new(tau + 0.3, 1.5));
        assert!((w.x - 0.3).abs() <= 1e-12 && w.y == 1.5, "{w:?}");
        let w = wrapped(&domain, periodic_u, Point2::new(-0.5, 0.2));
        assert!((w.x - (tau - 0.5)).abs() <= 1e-12, "{w:?}");
    }

    /// A foot past the edge of its support's domain is taken at the edge only where its
    /// distance from the foot the equations name is proved within twice the root's gap plus
    /// the solve's tolerance (and the form's own rounding): a plane whose domain ends `past`
    /// short of the foot at the leg 5 from a root `gap` above the plane. Taken a tenth of a
    /// micrometre past with the root as far off, refused three times as far past and with the
    /// root off by more than `FOOT_ROOT_GAP`. With no NURBS form to prove it on, the foot is
    /// judged by its Newton correction, as before the proof: taken and refused alike.
    #[test]
    fn a_foot_past_the_face_s_edge_is_taken_only_where_it_is_proved_near() {
        use super::{rim_foot, ProofSupport, RimEdge, FOOT_ROOT_GAP};
        use crate::geom::vector3d::{Point3, Vec3};
        use crate::kernel::{Kernel, KernelOptions};
        use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
        use crate::surface::plane::Plane;
        use crate::surface::surface::Surface;
        let k = Kernel::new(&KernelOptions::default());
        let n = Vec3::new(0.0, 0.0, 1.0);
        let surface = Surface::from(Plane::from_normal(Point3::ZERO, n));
        let at = |u: f64, v: f64| {
            surface
                .evaluate(&k, Point2::new(u, v), 0, 0, EvaluateFlags::default())
                .unwrap()[0][0]
        };
        let origin = at(0.0, 0.0);
        let du = at(1.0, 0.0) - origin;
        let scale = du.length();
        let b = du.unitize().unwrap();
        let tangent = n.cross(b);
        let z = 5.0;
        let tol = 1e-11 * (1.0 + z);
        let support = ProofSupport::of(&k, &surface).unwrap();
        assert!(support.is_some(), "a plane has a NURBS form");
        let take = |gap: f64, past: f64, support: Option<&ProofSupport>| {
            let root = origin + n * gap;
            let reach = (z * z - gap * gap).sqrt();
            let end = (reach - past) / scale;
            let domain = Extent2d::from_bounds(-10.0 / scale, -10.0, end, 10.0);
            let edge = RimEdge {
                domain: &domain,
                root,
                root_uv: Point2::new(0.0, 0.0),
                tangent,
                b,
                z,
                tol,
            };
            let got = rim_foot(&k, &surface, support, &edge, Point2::new(end + 1.0, 0.0)).unwrap();
            got.map(|(p, uv)| (p, uv, origin + b * reach))
        };
        let gap = 1e-7;
        let Some((p, uv, foot)) = take(gap, gap, support.as_ref()) else {
            panic!("past by the root's gap: not taken");
        };
        assert!(p.distance(foot) <= 2.0 * gap + tol, "{p:?} {foot:?}");
        assert!(
            p.distance(foot) <= 2.0 * FOOT_ROOT_GAP + tol,
            "{p:?} {foot:?}"
        );
        assert!(uv.y == 0.0, "{uv:?}");
        let Some((p, _, foot)) = take(gap, gap, None) else {
            panic!("no form: the estimate did not take it");
        };
        assert!(p.distance(foot) <= 2.0 * gap + tol, "{p:?} {foot:?}");
        assert!(
            take(gap, 3.0 * gap, support.as_ref()).is_none(),
            "past by more than twice the gap"
        );
        assert!(
            take(gap, 3.0 * gap, None).is_none(),
            "no form, past by more than twice the gap"
        );
        assert!(
            take(2.0 * FOOT_ROOT_GAP, gap, support.as_ref()).is_none(),
            "the root off the support"
        );
    }

    /// A foot just past a procedural blend's edge still lands: the blend's NURBS form is its
    /// net, only near its definition, so the foot is not proved on it but judged by its Newton
    /// correction, as before the proof. The root is a tenth of a micrometre off the blend at
    /// the middle of its domain, the foot on the far u edge at the same v, and the domain ends
    /// that far short of the foot: taken, near the foot; three times as far short: refused. A
    /// plane's form is the plane, so its feet are proved.
    #[test]
    fn a_foot_just_past_a_procedural_blend_s_edge_still_lands() {
        use super::{form_is_the_surface, rim_foot, ProofSupport, RimEdge};
        use crate::geom::vector3d::{Point3, Vec3};
        use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
        use crate::surface::plane::Plane;
        use crate::surface::surface::Surface;
        let (k, pb) = crate::surface::extend::test_support::round_blend(1, true);
        let blend = Surface::from(pb);
        let support = ProofSupport::of(&k, &blend).unwrap();
        assert!(support.is_some(), "a procedural blend has a form: its net");
        assert!(
            !form_is_the_surface(&k, &blend).unwrap(),
            "its net is not it"
        );
        let plane = Surface::from(Plane::from_normal(Point3::ZERO, Vec3::new(0.0, 0.0, 1.0)));
        assert!(
            form_is_the_surface(&k, &plane).unwrap(),
            "a plane's form is the plane"
        );
        let natural = blend.natural_uv_domain_with_nurb(&k).unwrap();
        let (lo, hi) = (natural.min(), natural.max());
        let jet = |uv: Point2| {
            let d = blend
                .evaluate(&k, uv, 1, 1, EvaluateFlags::default())
                .unwrap();
            (d[0][0], d[1][0], d[0][1])
        };
        let v = 0.5 * (lo.y + hi.y);
        let root_uv = Point2::new(0.5 * (lo.x + hi.x), v);
        let foot_uv = Point2::new(hi.x, v);
        let (on, ru, rv) = jet(root_uv);
        let (foot, fu, _) = jet(foot_uv);
        let gap = 1e-7;
        let root = on + ru.cross(rv).unitize().unwrap() * gap;
        // the foot's equations hold at `foot`: `|foot − root| = z`, `(foot − root)·tangent = 0`
        let w = foot - root;
        let z = w.length();
        let b = w.unitize().unwrap();
        let tangent = (rv - b * rv.dot(b)).unitize().unwrap();
        let tol = 1e-11 * (1.0 + root.max_dimension() + z);
        let take = |past: f64| {
            let domain = Extent2d::from_bounds(lo.x, lo.y, hi.x - past / fu.length(), hi.y);
            let edge = RimEdge {
                domain: &domain,
                root,
                root_uv,
                tangent,
                b,
                z,
                tol,
            };
            rim_foot(&k, &blend, support.as_ref(), &edge, foot_uv).unwrap()
        };
        let Some((p, uv)) = take(gap) else {
            panic!("a foot just past a procedural blend's edge did not land");
        };
        assert!(p.distance(foot) <= 2.0 * gap + tol, "{p:?} {foot:?}");
        assert!(uv.x < hi.x && uv.y == v, "{uv:?}");
        assert!(
            take(3.0 * gap).is_none(),
            "past by three times the root's gap"
        );
    }

    /// The quarter circle's weight at its middle control point.
    const W: f64 = core::f64::consts::FRAC_1_SQRT_2;

    /// The unit circle as nine rational quadratic control points `(x, y, w)` on the knots
    /// 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 4: a quarter turn a span.
    const CIRCLE: [(f64, f64, f64); 9] = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, W),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, W),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, W),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, W),
        (1.0, 0.0, 1.0),
    ];

    /// The rod's radius, its axis' `x` and `y`, and the plate's level.
    const ROD: (f64, f64, f64) = (15.0, 50.0, 10.0);

    /// The circle's angle at its parameter `u` in `0..=4`.
    fn angle(u: f64) -> f64 {
        let k = match u {
            u if u >= 3.0 => 3.0,
            u if u >= 2.0 => 2.0,
            u if u >= 1.0 => 1.0,
            _ => 0.0,
        };
        let t = u - k;
        let x = (1.0 - t) * (1.0 - t) + 2.0 * W * t * (1.0 - t);
        let y = 2.0 * W * t * (1.0 - t) + t * t;
        k * core::f64::consts::FRAC_PI_2 + det::atan2(y, x)
    }

    /// A rod standing on a plate, as the forms a joint's bound is enclosed on: the plate
    /// (bilinear, its parameters `x` and `y`), the rod's side (the circle swept up 40, `u`
    /// the circle's parameter and `v` the height above the plate), and the leader, the
    /// rod's circle on the plate.
    fn rod_on_a_plate() -> (Nurbs, Nurbs, NurbsCurve) {
        let (r, c, level) = ROD;
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
        let mut plate = Vec::new();
        for x in [0.0, 100.0] {
            for y in [0.0, 100.0] {
                plate.extend_from_slice(&[x, y, level, 1.0]);
            }
        }
        let (mut side, mut circle) = (Vec::new(), Vec::new());
        for (x, y, w) in CIRCLE {
            let (px, py) = (c + r * x, c + r * y);
            for z in [level, level + 40.0] {
                side.extend_from_slice(&[px * w, py * w, z * w, w]);
            }
            circle.extend_from_slice(&[px * w, py * w, level * w, w]);
        }
        (
            Nurbs {
                p: 1,
                q: 1,
                nu: 2,
                nv: 2,
                u: vec![0.0, 0.0, 100.0, 100.0],
                v: vec![0.0, 0.0, 100.0, 100.0],
                pw: plate,
            },
            Nurbs {
                p: 2,
                q: 1,
                nu: 9,
                nv: 2,
                u: knots.clone(),
                v: vec![0.0, 0.0, 40.0, 40.0],
                pw: side,
            },
            NurbsCurve {
                p: 2,
                n: 9,
                u: knots,
                pw: circle,
            },
        )
    }

    /// The plate's foot at the leader's parameter `s` with the leg `leg`: its `x` and `y`.
    fn plate_foot(s: f64, leg: f64) -> [f64; 2] {
        let (r, c, _) = ROD;
        let (sin, cos) = det::sin_cos(angle(s));
        [c + (r + leg) * cos, c + (r + leg) * sin]
    }

    /// The piece `from..to` of the joint with the legs `legs`, each foot's path as its
    /// proof would hold it: the plate's about the chord of its path, in a box half as wide
    /// again as 65 samples of it need, moved by `off` (the box moved back, so the foot is
    /// still in it); the rod's exact (`u` the leader's parameter, `v` the leg).
    fn piece(from: f64, to: f64, legs: [f64; 2], off: f64) -> BoundPiece {
        let [leg1, leg2] = legs;
        let middle = 0.5 * (from + to);
        let (a, b) = (plate_foot(from, leg1), plate_foot(to, leg1));
        let mid = [0.5 * (a[0] + b[0]) + off, 0.5 * (a[1] + b[1]) - off];
        let slope = [(b[0] - a[0]) / (to - from), (b[1] - a[1]) / (to - from)];
        let mut held = [Ivl::new(f64::INFINITY, f64::NEG_INFINITY); 2];
        for j in 0..=64 {
            let t = from + (to - from) * f64::from(j) / 64.0;
            let x = plate_foot(t, leg1);
            for (i, h) in held.iter_mut().enumerate() {
                let d = x[i] - (mid[i] + slope[i] * (t - middle));
                *h = Ivl::new(h.lo.min(d), h.hi.max(d));
            }
        }
        let held = held.map(|h| {
            let pad = 0.25 * (h.hi - h.lo) + 1e-12;
            Ivl::new(h.lo - pad, h.hi + pad)
        });
        let exact = [Ivl::new(-1e-12, 1e-12); 2];
        BoundPiece {
            from,
            to,
            paths: [
                PiecePath {
                    mid,
                    slope,
                    region: held,
                    held,
                },
                PiecePath {
                    mid: [middle, leg2],
                    slope: [1.0, 0.0],
                    region: exact,
                    held: exact,
                },
            ],
            turns: [[0.0; 2]; 2],
        }
    }

    /// The rod joint's two sides with the legs `legs`.
    fn sides<'a>(plate: &'a Nurbs, side: &'a Nurbs, legs: [f64; 2]) -> [BoundSide<'a>; 2] {
        let [leg1, leg2] = legs;
        [
            BoundSide {
                cn: plate,
                period: [None, None],
                leg: leg1,
            },
            BoundSide {
                cn: side,
                period: [Some(4.0), None],
                leg: leg2,
            },
        ]
    }

    /// The float below `x` and the float above it (positive `x`).
    fn beside(x: f64) -> (f64, f64) {
        (
            f64::from_bits(x.to_bits() - 1),
            f64::from_bits(x.to_bits() + 1),
        )
    }

    /// The bound on a concave sagitta round the rod with equal legs `leg`, the same at
    /// every parameter: both toes at 45 degrees, `(c / 2) tan(22.5 degrees)`. A convex arc's
    /// overhang bound there is the same: `(c / 2) tan((90 - 45) / 2 degrees)`.
    fn rod_bound(leg: f64) -> f64 {
        leg * core::f64::consts::FRAC_1_SQRT_2 * det::tan(core::f64::consts::FRAC_PI_8)
    }

    /// A part that runs across a knot of the leader is not enclosed (the leader's model is
    /// one polynomial piece's), and a piece across one is cut there and enclosed part by
    /// part: round the rod (knots a quarter turn apart) the lower end over such a piece is
    /// the closed form's to a ten-thousandth and never above it, for a concave arc's bound
    /// and for a convex arc's overhang bound (the same closed form at these toes). So with
    /// the knot a float inside either end of the piece, where the part cut off is a float
    /// wide and its middle is one of its ends.
    #[test]
    fn a_piece_across_a_knot_of_the_leader_is_enclosed_part_by_part() {
        let (plate, side, leader) = rod_on_a_plate();
        let legs = [4.0; 2];
        let both = sides(&plate, &side, legs);
        let across = piece(0.96, 1.05, legs, 0.0);
        let whole = part_bound(&across, &both, &leader, 0.96, 1.05, ArcBound::Concave).unwrap();
        assert!(whole.is_none(), "enclosed across the knot: {whole:?}");
        let truth = rod_bound(4.0);
        for (from, to) in [
            (0.96, 1.05),
            (beside(1.0).0, 1.05),
            (0.96, beside(1.0).1),
            (beside(2.0).0, 2.05),
            (2.96, beside(3.0).1),
        ] {
            let pieces = [piece(from, to, legs, 0.0)];
            for arc in [ArcBound::Concave, ArcBound::Overhang] {
                let (lower, _) = least_bound(&pieces, &both, &leader, arc, &|| Ok(()))
                    .unwrap()
                    .unwrap_or_else(|why| panic!("{arc:?} {from}..{to}: {why}"));
                assert!(
                    lower <= truth * (1.0 + 1e-12) && lower >= truth * (1.0 - 1e-4),
                    "{arc:?} {from}..{to}: {lower} against {truth}"
                );
            }
        }
    }

    /// A foot is enclosed from a box that does not hold 0: with no Newton step the path's
    /// polynomial is the line the piece was proved about, here moved half a millimetre off
    /// the foot's path with its box moved back, and the mean value's Jacobian is needed
    /// between the two (taken over the box alone, the step finds no foot on the cell). The
    /// plate's foot round the rod stays inside the model at 33 parameters of the part.
    #[test]
    fn a_foot_is_enclosed_about_a_path_its_box_is_far_from() {
        use crate::blend::fillet_section::feet_tm::curve_derivs_tm;
        let (plate, side, leader) = rod_on_a_plate();
        let legs = [4.0; 2];
        let both = sides(&plate, &side, legs);
        let (from, to) = (0.40, 0.44);
        let (at, delta) = (0.5 * (from + to), 0.5 * (to - from) * (1.0 + 1e-12));
        let derivatives = curve_derivs_tm(&leader, at, delta, 1, 2).unwrap();
        let (e, e1) = (&derivatives[0], &derivatives[1]);
        for off in [0.0, 0.5, -0.5] {
            let moved = piece(from, to, legs, off);
            let path = &moved.paths[0];
            let line = [0, 1].map(|i| {
                Ft::from_poly(
                    &[Ivl::from(path.mid[i]), Ivl::from(path.slope[i] * delta)],
                    Ivl::from(0.0),
                )
            });
            let found = foot_on_cell(&both[0], [(0.0, 1), (0.0, 1)], line, path.held, e, e1, 0)
                .unwrap()
                .expect("the foot is enclosed");
            let [(foot, _)] = found.as_slice() else {
                panic!("off by {off}: {} feet", found.len());
            };
            for j in 0..=32 {
                let t = -1.0 + f64::from(j) / 16.0;
                let [x, y] = plate_foot(at + delta * t, 4.0);
                let (bx, by) = (foot.x.at(t), foot.y.at(t));
                assert!(
                    bx.lo <= x && x <= bx.hi && by.lo <= y && y <= by.hi,
                    "off by {off} at {t}: ({x}, {y}) outside {bx:?}, {by:?}"
                );
            }
        }
    }

    /// A concave arc's bound at a foot, and a convex arc's overhang bound, is enclosed only
    /// where the other foot stays off the support's tangent plane at the foot: with the other
    /// foot crossing it over the part there is none, and with it clear of the plane there is
    /// one.
    #[test]
    fn a_concave_arc_s_other_foot_is_enclosed_off_the_tangent_plane() {
        let fixed = |x: f64| Ft::constant(Ivl::from(x));
        let point = |x: f64, y: f64, z: Ft| V3 {
            x: fixed(x),
            y: fixed(y),
            z,
        };
        let (foot, root) = (point(0.0, 0.0, fixed(0.0)), point(-1.0, 0.0, fixed(0.0)));
        let (normal, tangent) = (point(0.0, 0.0, fixed(1.0)), point(0.0, 1.0, fixed(0.0)));
        // the other foot's height over the tangent plane: from -0.5 to 0.5, and 0.4 to 0.6
        let crossing = Ft::from_poly(&[Ivl::from(0.0), Ivl::from(0.5)], Ivl::from(0.0));
        let clear = Ft::from_poly(&[Ivl::from(0.5), Ivl::from(0.1)], Ivl::from(0.0));
        let bound = |height: Ft, arc: ArcBound| {
            let other = point(-0.5, 0.0, height);
            toe_bound_over(&foot, &other, &normal, &root, &tangent, arc, [0.0; 2])
        };
        for arc in [ArcBound::Concave, ArcBound::Overhang] {
            assert!(
                bound(crossing, arc).is_none(),
                "{arc:?}: a bound with the other foot across"
            );
            let (lower, upper) = bound(clear, arc).expect("a bound with the other foot clear");
            assert!(lower > 0.0 && lower <= upper, "{arc:?}: {lower} {upper}");
        }
    }

    /// How far a section turns round its foot, by hand: the wall `z = x^2 / 80` along `y` with
    /// the root at x = 0 and the foot at x = 6. The wall's slope is 0.15 at the foot, and the
    /// line from the foot to the root has the slope 0.075, so the turn towards the bead is at
    /// least `atan 0.15 - atan 0.075` = 4.24 degrees, half of it a tangent of 0.0370. The box
    /// reaches an eighth of the leg, 0.7438 in x, past both: to the slopes -0.0186 and 0.1686
    /// there, 0.1691 / 2 and 0.0182 / 2 as half tangents from the foot's own, within a
    /// twentieth of which the enclosure has to stay.
    #[test]
    fn a_section_s_turn_round_its_foot_holds_the_line_to_the_root() {
        use super::ProofSupport;
        use crate::geom::vector3d::{Point3, Vec3};
        use crate::kernel::{Kernel, KernelOptions};
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        use crate::surface::surface::Surface;
        let k = Kernel::new(&KernelOptions::default());
        // x = -20 + 40 u and x^2 by their control values, y = 10 v
        let net: Vec<Point3> = [(-20.0, 400.0), (0.0, -400.0), (20.0, 400.0)]
            .iter()
            .flat_map(|&(x, xx)| [0.0, 10.0].map(|y| Point3::new(x, y, xx / 80.0)))
            .collect();
        let wall = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: 1,
                control_points: &net,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 3],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        let form = ProofSupport::of(&k, &wall).unwrap().unwrap();
        let leader = NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 0.0, 1.0],
        };
        let leg = 36.2025_f64.sqrt();
        let boxes = [[0.5, 0.5], [0.65, 0.5]].map(|uv: [f64; 2]| uv.map(Ivl::from));
        let across = Vec3::new(-6.0, 0.0, leg - 0.45);
        let ([towards, away], [u, _]) = form
            .section_turns(&leader, [0.5, 0.5], boxes, across, [leg; 2])
            .unwrap()
            .expect("the turn is enclosed");
        assert!((0.0370..=0.0846 * 1.05).contains(&towards), "{towards}");
        assert!((0.0..=0.0091 * 1.05).contains(&away), "{away}");
        assert!(
            (u.lo - 0.4814).abs() < 1e-3 && (u.hi - 0.6686).abs() < 1e-3,
            "{u:?}"
        );
    }

    /// A wall that turns towards the bead beyond the foot comes round to the chord once the
    /// angle at the foot and that turn make a half turn. The chord 1 long, 30 degrees off the
    /// wall's line beyond the foot: the angle at the foot is 150, so the turn has to stay below
    /// 30, half of it a tangent of tan 15 = 0.2679. At 0.25 a concave arc is bounded by
    /// `tan 75 / 2` = 1.8660 (nothing turned towards the bead), at 0.28 by nothing.
    #[test]
    fn a_concave_arc_is_not_bounded_where_the_wall_comes_round_to_the_chord() {
        let point = |x: f64, y: f64, z: f64| V3 {
            x: Ft::constant(Ivl::from(x)),
            y: Ft::constant(Ivl::from(y)),
            z: Ft::constant(Ivl::from(z)),
        };
        let (foot, root) = (point(0.0, 0.0, 0.0), point(-1.0, 0.0, 0.0));
        let other = point(0.75_f64.sqrt(), 0.0, 0.5);
        let (normal, tangent) = (point(0.0, 0.0, 1.0), point(0.0, 1.0, 0.0));
        let bound = |away: f64| {
            let (arc, turn) = (ArcBound::Concave, [0.0, away]);
            toe_bound_over(&foot, &other, &normal, &root, &tangent, arc, turn)
        };
        for away in [0.0, 0.25] {
            let (lower, _) = bound(away).expect("the wall stays off the chord");
            assert!((lower - 1.8660).abs() < 1e-4, "{away}: {lower}");
        }
        assert!(bound(0.28).is_none(), "the wall reaches the chord");
    }

    /// The other face's line for a half, the chord 4 long and the root 30 degrees off it at the
    /// other foot (150 for a convex half, whose line beyond that foot is then at 30 too). Straight,
    /// the line allows `(1 + sqrt 2)^2 tan 15` = 1.5617 and the half's one piece `sqrt(0.95 /
    /// 1.05)` = 0.9512, the less. A wall that turns by 5.725 and 11.421 degrees (tangents of the
    /// halves 0.05 and 0.1) leaves 12.854 degrees: `(1 + sqrt 2)^2 tan 6.427` = 0.6565. Turned past
    /// 30 degrees the bound is under 0, and past a half turn there is none.
    #[test]
    fn a_half_s_other_line_is_moved_by_that_wall_s_turn() {
        use super::other_face_over;
        let point = |x: f64, y: f64| V3 {
            x: Ft::constant(Ivl::from(x)),
            y: Ft::constant(Ivl::from(y)),
            z: Ft::constant(Ivl::from(0.0)),
        };
        let (foot, other) = (point(4.0, 0.0), point(0.0, 0.0));
        let x = 0.75_f64.sqrt();
        for (arc, root) in [
            (ArcBound::Concave, point(x, 0.5)),
            (ArcBound::Overhang, point(-x, 0.5)),
        ] {
            let bound = |turn: [f64; 2]| other_face_over(&foot, &other, &root, arc, turn);
            for (turn, want) in [([0.0, 0.0], 0.9512), ([0.05, 0.1], 0.6565)] {
                let (lower, upper) = bound(turn).expect("the line is enclosed");
                assert!((lower - want).abs() < 1e-4, "{arc:?} {turn:?}: {lower}");
                assert!((upper - want).abs() < 1e-4, "{arc:?} {turn:?}: {upper}");
            }
            assert!(bound([0.2, 0.2]).expect("enclosed").0 < 0.0, "{arc:?}");
            assert!(bound([1.0, 1.0]).is_none(), "{arc:?}");
        }
    }

    /// On a plane a concave arc's other foot has to lie on the side the other face leaves
    /// the root on. Between the planes `y = 0` and `x = 0` along `z`, the foot on `x = 0`
    /// at `y = 4` is there; mirrored to `y = -4`, as on a curved support that has come back
    /// through the plane's level, the first plane is not proved.
    #[test]
    fn a_concave_arc_on_a_plane_needs_the_other_foot_on_the_bead_s_side() {
        use super::{leader_of, normal_at, FootBlend, FootStation};
        use crate::curve::curve::Curve;
        use crate::geom::extent1d::Extent1d;
        use crate::geom::vector3d::{Point3, Vec3};
        use crate::kernel::{Kernel, KernelOptions};
        use crate::primitive::api_curves::create_line_segment;
        use crate::surface::plane::Plane;
        use crate::surface::surface::Surface;
        let k = Kernel::new(&KernelOptions::default());
        let line =
            create_line_segment(Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 10.0)).unwrap();
        let leader = leader_of(&Curve::from(line)).unwrap();
        let (knots, _) = leader.knots(None).unwrap();
        let (lo, hi) = (*knots.first().unwrap(), *knots.last().unwrap());
        let interval = Extent1d::from_min_max(lo, hi);
        let tangent = Vec3::new(0.0, 0.0, 1.0);
        let origin = Point2::new(0.0, 0.0);
        // each plane's normal and the direction it leaves the root in
        let planes = [
            (Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
        ];
        let surfaces = planes.map(|(n, _)| Surface::from(Plane::from_normal(Point3::ZERO, n)));
        let mut sides = [1.0; 2];
        for ((surface, (_, into)), side) in surfaces.iter().zip(planes).zip(sides.iter_mut()) {
            let n = normal_at(&k, surface, origin).unwrap().unwrap();
            if n.cross(tangent).dot(into) < 0.0 {
                *side = -1.0;
            }
        }
        let [first, second] = surfaces;
        let blend =
            FootBlend::from_parts(leader, interval, [Some(first), Some(second)], sides).unwrap();
        let station = |y: f64| FootStation {
            t: 0.5 * (interval.min() + interval.max()),
            root: Point3::new(0.0, 0.0, 5.0),
            tangent,
            feet: [Point3::new(4.0, 0.0, 5.0), Point3::new(0.0, y, 5.0)],
            uv: [origin; 2],
            root_uv: [origin; 2],
        };
        assert_eq!(blend.arc_unproved(&k, &station(4.0)).unwrap(), None);
        assert_eq!(blend.arc_unproved(&k, &station(-4.0)).unwrap(), Some(0));
    }

    /// A square inside corner between two planes along the z axis from 0 to 10, as a foot
    /// blend, with the leader's interval.
    fn square_corner(k: &crate::kernel::Kernel) -> (super::FootBlend, [f64; 2]) {
        use super::{leader_of, normal_at, FootBlend};
        use crate::curve::curve::Curve;
        use crate::geom::extent1d::Extent1d;
        use crate::geom::vector3d::{Point3, Vec3};
        use crate::primitive::api_curves::create_line_segment;
        use crate::surface::plane::Plane;
        use crate::surface::surface::Surface;
        let line =
            create_line_segment(Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 10.0)).unwrap();
        let leader = leader_of(&Curve::from(line)).unwrap();
        let (knots, _) = leader.knots(None).unwrap();
        let (lo, hi) = (*knots.first().unwrap(), *knots.last().unwrap());
        let interval = Extent1d::from_min_max(lo, hi);
        let tangent = Vec3::new(0.0, 0.0, 1.0);
        let origin = Point2::new(0.0, 0.0);
        // each plane's normal and the direction it leaves the root in
        let planes = [
            (Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
        ];
        let surfaces = planes.map(|(n, _)| Surface::from(Plane::from_normal(Point3::ZERO, n)));
        let mut sides = [1.0; 2];
        for ((surface, (_, into)), side) in surfaces.iter().zip(planes).zip(sides.iter_mut()) {
            let n = normal_at(k, surface, origin).unwrap().unwrap();
            if n.cross(tangent).dot(into) < 0.0 {
                *side = -1.0;
            }
        }
        let [first, second] = surfaces;
        let blend =
            FootBlend::from_parts(leader, interval, [Some(first), Some(second)], sides).unwrap();
        (blend, [lo, hi])
    }

    /// A wall standing on the plane z = 0 along the plane cubic with the control points `path`, as a
    /// foot blend on the side the cubic bends to, its supports and sides, and the leader's interval:
    /// short of the wall's own ends, past which a foot's box is not enclosed on its net.
    #[allow(clippy::type_complexity)]
    fn wall_along(
        k: &crate::kernel::Kernel,
        path: [[f64; 2]; 4],
    ) -> (
        super::FootBlend,
        ([crate::surface::surface::Surface; 2], [f64; 2]),
        [f64; 2],
    ) {
        use super::{normal_at, FootBlend};
        use crate::geom::extent1d::Extent1d;
        use crate::geom::vector3d::{Point3, Vec3};
        use crate::nurbs::b_spline_curve::{
            BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
        };
        use crate::nurbs::b_spline_surface::p1::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        use crate::surface::plane::Plane;
        use crate::surface::surface::Surface;
        let at = |z: f64| path.map(|[x, y]| Point3::new(x, y, z));
        let leader = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &at(0.0),
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[4, 4],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let points: Vec<Point3> = at(0.0)
            .into_iter()
            .zip(at(20.0))
            .flat_map(|(p, q)| [p, q])
            .collect();
        let wall = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[4, 4],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let up = Vec3::new(0.0, 0.0, 1.0);
        let supports = [
            Surface::from(Plane::from_normal(Point3::ZERO, up)),
            Surface::from(wall),
        ];
        // the joint starts along x and bends towards y
        let tangent = Vec3::new(1.0, 0.0, 0.0);
        let sides = [(0, Vec3::new(0.0, 1.0, 0.0)), (1, up)].map(|(i, into)| {
            let n = normal_at(k, &supports[i], Point2::new(0.0, 0.0))
                .unwrap()
                .unwrap();
            if n.cross(tangent).dot(into) < 0.0 {
                -1.0
            } else {
                1.0
            }
        });
        let own = supports.clone().map(Some);
        let joint = [0.02, 0.98];
        let interval = Extent1d::from_min_max(joint[0], joint[1]);
        let blend = FootBlend::from_parts(leader, interval, own, sides).unwrap();
        (blend, (supports, sides), joint)
    }

    /// W29 (#24180): the net of a joint about 350 mm long, evenly bent or with one tight part
    /// (radius about 60), is certified over all of it, a flat face and a convex one, and is the same
    /// to the last bit whether its proofs run on one thread or beside each other; the stations and
    /// both times are printed. Another definition's net is refused, its own is not.
    #[test]
    fn a_long_joint_s_net_is_certified_all_along() {
        use super::{BeadEnd, BeadFace, FootBlendDefinition, FootBlendParts, WELD_FIT_TOLERANCE};
        use crate::surface::surface::Surface;
        use crate::{Kernel, KernelOptions};
        let k = Kernel::new(&KernelOptions::default());
        let (tol, legs) = (WELD_FIT_TOLERANCE, [3.0; 2]);
        // (on a pool's own thread the proofs go to threads started for them, whoever holds the kept
        // workers: `beside::work_beside`)
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let joints = [
            (
                "even bend",
                [[0.0, 0.0], [110.0, 0.0], [200.0, 90.0], [200.0, 200.0]],
            ),
            (
                "one tight part",
                [[0.0, 0.0], [190.0, 0.0], [200.0, 10.0], [200.0, 200.0]],
            ),
        ];
        for (what, path) in joints {
            let (blend, (supports, sides), [a, b]) = wall_along(&k, path);
            for face in [BeadFace::Arc(0.0), BeadFace::Arc(0.3)] {
                let build = || blend.segment(&k, legs, face, tol, a, b, None).unwrap();
                let alone = || crate::beside::among_workers(build);
                let time = |build: &dyn Fn() -> super::Segment| {
                    let once = |_| {
                        let from = std::time::Instant::now();
                        let _ = build();
                        from.elapsed().as_secs_f64()
                    };
                    (0..3).map(once).fold(f64::INFINITY, f64::min)
                };
                let (one, best) = (time(&alone), time(&build));
                let segment = build();
                let (net, same) = (
                    segment.face.canonical().unwrap(),
                    alone().face.canonical().unwrap(),
                );
                assert!(
                    net.control_points == same.control_points
                        && net.weights == same.weights
                        && net.u_knots == same.u_knots,
                    "{what} {face:?}: the net depends on the threads"
                );
                if solidcore_par::threads() > 1 {
                    let threaded = pool.install(|| {
                        let k = Kernel::new(&KernelOptions::default());
                        assert!(!crate::beside::declines(&k), "no thread to share with");
                        let (blend, _, [a, b]) = wall_along(&k, path);
                        let made = blend.segment(&k, legs, face, tol, a, b, None).unwrap();
                        let net = made.face.canonical().unwrap();
                        (
                            net.control_points.clone(),
                            net.weights.clone(),
                            net.u_knots.clone(),
                        )
                    });
                    assert!(
                        threaded.0 == net.control_points
                            && threaded.1 == net.weights
                            && threaded.2 == net.u_knots,
                        "{what} {face:?}: the net made on worker threads is another"
                    );
                }
                let bound = segment.bound.unwrap();
                println!(
                    "W29 {what}, {face:?}: {} stations, {:.1} ms on one thread, {:.1} ms on all, within {bound:.1e}",
                    net.u_knots.len(),
                    1e3 * one,
                    1e3 * best
                );
                assert!(bound <= tol, "{what}: {bound}");
                // (with the feature on: where the time goes, by scope, over the four builds)
                #[cfg(feature = "profile")]
                {
                    let mut lines = Vec::new();
                    k.take_profile().write_jsonl(&mut lines).unwrap();
                    for line in String::from_utf8(lines).unwrap().lines() {
                        if line.contains("\"summary\"") {
                            println!("W29 scope {what}, {face:?}: {line}");
                        }
                    }
                }
                let net = Surface::from(segment.face);
                let definition = |legs: [f64; 2]| {
                    FootBlendDefinition::from_parts(FootBlendParts {
                        supports: supports.clone(),
                        sides,
                        leader: blend.leader().clone(),
                        interval: [a, b],
                        legs,
                        face,
                        spans: vec![[a, b]],
                        ends: [BeadEnd::Square; 2],
                        ramp: None,
                        half: None,
                        tol,
                        motions: Vec::new(),
                    })
                };
                assert_eq!(definition(legs).recertify(&k, &net).unwrap(), tol, "{what}");
                assert!(definition([3.1; 2]).recertify(&k, &net).is_err());
            }
        }
    }

    /// A web standing on a round of radius 2 mm, square to it at the middle of its section: how far
    /// the round's section turns round the foot is read on its net only where the net lies within
    /// the bead's fit tolerance of the round (0.01 mm). Stated within 1 micrometre or just at the
    /// tolerance it is read, stated within 0.02 mm it is not, at one station and over a span.
    #[test]
    fn a_round_s_turns_are_read_only_on_a_net_near_it() {
        use super::WELD_FIT_TOLERANCE;
        use super::{leader_of, normal_at, BoundPiece, FootBlend, ProofSupport};
        use crate::blend::fillet_section::certificate::NurbsCurve;
        use crate::curve::curve::Curve;
        use crate::geom::extent1d::Extent1d;
        use crate::geom::vector3d::Vec3;
        use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
        use crate::primitive::api_curves::create_line_segment;
        use crate::surface::plane::Plane;
        use crate::surface::surface::Surface;
        for (bound, is_read) in [(1e-3, true), (WELD_FIT_TOLERANCE, true), (0.02, false)] {
            let (k, round) = crate::surface::extend::test_support::round_blend_within(bound);
            assert!(round.bound() == bound, "{} for {bound}", round.bound());
            let round = Surface::from(round);
            let domain = round.natural_uv_domain_with_nurb(&k).unwrap();
            let (lo, hi) = (domain.min(), domain.max());
            // (u runs along the round, v across it)
            let v = 0.5 * (lo.y + hi.y);
            let at = |u: f64| {
                let d = round
                    .evaluate(&k, Point2::new(u, v), 1, 1, EvaluateFlags::default())
                    .unwrap();
                (d[0][0], d[0][1])
            };
            let ((from, across), (to, _)) = (at(lo.x), at(hi.x));
            let tangent = (to - from).unitize().unwrap();
            let up = normal_at(&k, &round, Point2::new(lo.x, v))
                .unwrap()
                .unwrap();
            let web = Surface::from(Plane::from_normal(from, up.cross(tangent)));
            let origin = Point2::new(0.0, 0.0);
            let web_normal = normal_at(&k, &web, origin).unwrap().unwrap();
            // towards the round's axis, the side its section curves to: a corner under a right angle
            let axis = Vec3::new(0.0, 2.0, 2.0) - Vec3::new(0.0, from.y, from.z);
            let side = |n: Vec3, into: Vec3| {
                if n.cross(tangent).dot(into) < 0.0 {
                    -1.0
                } else {
                    1.0
                }
            };
            let sides = [side(up, across), side(web_normal, axis)];
            let leader = leader_of(&Curve::from(create_line_segment(from, to).unwrap())).unwrap();
            let (knots, _) = leader.knots(None).unwrap();
            let (a, b) = (*knots.first().unwrap(), *knots.last().unwrap());
            let interval = Extent1d::from_min_max(a, b);
            let blend =
                FootBlend::from_parts(leader, interval, [Some(round), Some(web)], sides).unwrap();
            let legs = [0.5, 0.5];
            let station = blend.station(&k, 0.5 * (a + b), legs, None).unwrap();
            let turns = blend.station_turns(&k, &station).unwrap();
            assert_eq!(turns.is_some(), is_read, "net within {bound}: {turns:?}");
            if let Some([[towards, away], web]) = turns {
                assert!(towards.max(away) > 0.0, "a round's section turns");
                assert_eq!(web, [0.0; 2], "a plane's does not");
            }
            let forms = blend.proof_forms(&k).unwrap();
            let [Some(first), Some(second)] = &forms else {
                panic!("a round and a plane have forms");
            };
            let over = NurbsCurve::of(&blend.leader).unwrap();
            let near = |by: f64| {
                let t = a + (0.5 + by) * (b - a);
                blend.station(&k, t, legs, Some(&station)).unwrap()
            };
            let (from, to) = (near(-0.01), near(0.01));
            let path = |i: usize, form: &ProofSupport| {
                let (leg, feet) = (Ivl::from(legs[i]), [from.feet[i], to.feet[i]]);
                let proved = FootBlend::prove_piece(
                    &k, form, &over, from.t, to.t, leg, feet[0], feet[1], &mut None,
                );
                let (.., path) = proved.unwrap().expect("the foot is proved over the span");
                path
            };
            let mut pieces = [BoundPiece {
                from: from.t,
                to: to.t,
                paths: [path(0, first), path(1, second)],
                turns: [[0.0; 2]; 2],
            }];
            let unread = blend.turn_pieces(&k, [first, second], &over, legs, &mut pieces);
            let expected = (!is_read).then_some(0);
            assert_eq!(unread.unwrap(), expected, "net within {bound}");
        }
    }

    /// How many of the polls `run` makes of the kernel's cancel token are this operation's
    /// own: `run` is stopped at each of its polls in turn, and those that stop it as
    /// cancelled by `OP` are counted. Uncancelled, `run` has to pass.
    fn own_polls<T>(run: impl Fn(&crate::kernel::Kernel) -> crate::Result<T>) -> u64 {
        use super::OP;
        use crate::kernel::{CancelToken, Kernel, KernelOptions};
        use crate::SolidError;
        let counting = CancelToken::after_polls(u64::MAX);
        let mut k = Kernel::new(&KernelOptions::default());
        k.set_cancel_token(counting.clone());
        assert!(run(&k).is_ok(), "the proof does not pass uncancelled");
        let total = counting.polls().unwrap();
        let mut own = 0;
        for limit in 1..=total {
            let mut k = Kernel::new(&KernelOptions::default());
            k.set_cancel_token(CancelToken::after_polls(limit));
            if let Err(SolidError::Cancelled { operation }) = run(&k) {
                if operation == OP {
                    own += 1;
                }
            }
        }
        own
    }

    /// A point within the pad of a box over the station next to its own is not cleared: the
    /// stations asked of the strip's enclosure are the point's own widened by as far as the
    /// pad moves them ([`super::StripRoots::widened`]). Two boxes along x over the stations
    /// 0 to 1 and 1 to 2, a gap between them; the joint `e(t) = (t, 0, 0)` (`g = x − t`,
    /// `g_t = −1`, `|e′| = 1`); the point at x = 0.9995, its station 0.9995, the pad 0.001:
    /// within the pad of the second box only. Asked over its own station alone it would be
    /// cleared.
    #[test]
    fn a_point_within_the_pad_of_the_next_station_s_box_is_not_cleared() {
        use super::{StripCover, StripRoots};
        use crate::blend::fillet_section::interval::Ivl;
        use crate::blend::fillet_section::series::V3;
        let span = |x0: f64, x1: f64| V3 {
            x: Ivl::new(x0, x1),
            y: Ivl::new(-1.0, 1.0),
            z: Ivl::new(-1.0, 1.0),
        };
        let cover = StripCover {
            boxes: vec![([0.0, 1.0], span(0.0, 0.998)), ([1.0, 2.0], span(1.0, 2.0))],
            widen: 0.0,
        };
        let p = V3 {
            x: Ivl::from(0.9995),
            y: Ivl::from(0.0),
            z: Ivl::from(0.0),
        };
        let roots = StripRoots {
            ts: Ivl::from(0.9995),
            piece: [0.0, 2.0],
            gt: Ivl::from(-1.0),
            speed: 1.0,
        };
        let own = Ivl::from(0.9995);
        assert!(cover.clears(p, own, 0.0), "off both boxes with no pad");
        assert!(
            cover.clears(p, own, 1e-3),
            "its own station's box alone is not within the pad"
        );
        let widened = roots.widened(1e-3).unwrap();
        assert!(widened.hi >= 1.0005, "{widened:?}");
        assert!(
            !cover.clears(p, widened, 1e-3),
            "cleared within the pad of the next station's box"
        );
    }

    /// A cancelled proof stops at its next piece. The sagitta bound's work list polls what
    /// it is given before each part: stopped at any of its polls it returns the cancellation
    /// at once. The rise's and the feet's work lists poll the kernel's token before each
    /// piece: each is stopped by polls of its own. With a poll taken out, the bound's is
    /// never called, the rise has no poll of its own, and the feet's proof has no more
    /// than the rise's.
    #[test]
    fn a_cancelled_proof_stops_at_its_next_piece() {
        use super::OP;
        use crate::kernel::{Kernel, KernelOptions};
        use crate::SolidError;
        use core::cell::Cell;
        // the bound over a piece across a knot of the leader: two parts at least
        let (plate, side, leader) = rod_on_a_plate();
        let legs = [4.0; 2];
        let both = sides(&plate, &side, legs);
        let pieces = [piece(0.96, 1.05, legs, 0.0)];
        let (polls, stop_at) = (Cell::new(0_u32), Cell::new(u32::MAX));
        let poll = || {
            polls.set(polls.get() + 1);
            if polls.get() >= stop_at.get() {
                Err(SolidError::cancelled(OP))
            } else {
                Ok(())
            }
        };
        let free = least_bound(&pieces, &both, &leader, ArcBound::Concave, &poll).unwrap();
        assert!(free.is_ok(), "{free:?}");
        let total = polls.get();
        assert!(total >= 2, "the bound's work list polled {total} times");
        for stop in 1..=total {
            polls.set(0);
            stop_at.set(stop);
            let stopped = least_bound(&pieces, &both, &leader, ArcBound::Concave, &poll);
            assert!(
                matches!(stopped, Err(SolidError::Cancelled { .. })),
                "poll {stop}: {stopped:?}"
            );
            assert_eq!(polls.get(), stop, "the bound ran on after poll {stop}");
        }
        // the rise and the feet in a square corner, by the kernel's token
        let k = Kernel::new(&KernelOptions::default());
        let (blend, segment) = square_corner(&k);
        let rise = own_polls(|k| blend.prove_rise(k, segment));
        assert!(rise > 0, "the rise's work list does not poll");
        let with_feet = own_polls(|k| blend.prove_segment(k, [5.0; 2], segment));
        assert!(
            with_feet > rise,
            "the feet's work list does not poll: {with_feet} polls with the rise's {rise}"
        );
    }

    /// The rise's normals are enclosed over the root's place on a support, proved, not over
    /// the box between the root's two ends. On `S(u, v) = (u, v, v²)` the root `u = t`,
    /// `v = 4t(1 − t)` has the same `v` at both ends of a piece about `t = 1/2` and a larger
    /// one between them, `v = 1` in the middle, where the normal is `(0, −2, 1)`. The proved
    /// box holds the root at every parameter sampled and the normal over it holds the
    /// middle's; the normal over the box between the ends does not.
    #[test]
    fn a_root_that_curves_between_its_ends_is_enclosed_with_its_normal() {
        use super::{icross, FootBlend, ProofSupport};
        use crate::geom::vector3d::Point3;
        use crate::kernel::{Kernel, KernelOptions};
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::surface::surface::Surface;
        let k = Kernel::new(&KernelOptions::default());
        // S over u in 0..1 and v in 0..2: a line in u, the parabola (v, v²) in v
        let net: Vec<Vec<CPoint>> = [0.0, 1.0]
            .iter()
            .map(|&u| {
                [(0.0, 0.0), (1.0, 0.0), (2.0, 4.0)]
                    .iter()
                    .map(|&(v, z)| CPoint::new(u, v, z, NOW))
                    .collect()
            })
            .collect();
        let (across, up) = ([0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 0.0, 2.0, 2.0, 2.0]);
        let surface =
            Surface::from(BSplineSurface::from_data(1, 2, 1, 2, 3, 5, &net, &across, &up).unwrap());
        let support = ProofSupport::of(&k, &surface).unwrap().unwrap();
        // the leader e(t) = S(t, 4t(1 − t)) = (t, 4t(1 − t), 16t²(1 − t)²), of degree 4
        let third = 1.0 / 3.0;
        let mut pw = Vec::new();
        for (x, y, z) in [
            (0.0, 0.0, 0.0),
            (0.25, 1.0, 0.0),
            (0.5, 4.0 * third, 8.0 * third),
            (0.75, 1.0, 0.0),
            (1.0, 0.0, 0.0),
        ] {
            pw.extend_from_slice(&[x, y, z, 1.0]);
        }
        let leader = NurbsCurve {
            p: 4,
            n: 5,
            u: vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            pw,
        };
        let root = |t: f64| {
            let v = 4.0 * t * (1.0 - t);
            Point3::new(t, v, v * v)
        };
        // the widest of four pieces about the middle that is proved (the proof halves too)
        let proved = [0.25, 0.125, 0.0625, 0.03125].into_iter().find_map(|half| {
            let piece = [0.5 - half, 0.5 + half];
            FootBlend::root_box(&k, &support, &leader, piece.map(root), piece)
                .unwrap()
                .map(|held| (piece, held))
        });
        let ([lo, hi], held) = proved.expect("the root's place is proved over no piece");
        let inside = |x: f64, iv: Ivl| iv.lo - 1e-12 <= x && x <= iv.hi + 1e-12;
        for i in 0..=16_u32 {
            let t = lo + (hi - lo) * f64::from(i) / 16.0;
            let v = 4.0 * t * (1.0 - t);
            assert!(
                inside(t, held[0]) && inside(v, held[1]),
                "the root at t = {t}, ({t}, {v}), is not in {held:?}"
            );
        }
        let normal_over = |x: [Ivl; 2]| {
            let p = support.partials(x, 1).unwrap().unwrap();
            icross(p.at(1, 0), p.at(0, 1))
        };
        let n = normal_over(held);
        assert!(
            inside(0.0, n.x) && inside(-2.0, n.y) && inside(1.0, n.z),
            "the middle's normal (0, -2, 1) is not in {n:?}"
        );
        // the box between the piece's ends: the same v at both, so not the middle's normal
        let ends = normal_over([Ivl::new(lo, hi), Ivl::from(4.0 * lo * (1.0 - lo))]);
        assert!(
            !inside(-2.0, ends.y),
            "the box between the ends holds the middle's normal: {ends:?}"
        );
    }

    /// A strip is enclosed only where it is asked. In a square corner, legs of 5, the point of
    /// the first plane at 2.5 from the root at the joint's start lies in the strip: the first
    /// stretch alone says so. The same point 1000 off is clear, which is said only once every
    /// stretch is enclosed; and stations past the joint's end clear nothing.
    #[test]
    fn a_strip_is_enclosed_only_over_the_stretches_asked() {
        use crate::kernel::{Kernel, KernelOptions};
        let k = Kernel::new(&KernelOptions::default());
        let (blend, [lo, hi]) = square_corner(&k);
        let mut strip = blend.strip_stretches(&k, 0, [5.0; 2]).unwrap().unwrap();
        let half = blend.try_station(&k, lo, [2.5; 2], None).unwrap().unwrap();
        let [foot, _] = half.feet;
        let at = |off: f64| V3 {
            x: Ivl::from(foot.x + off),
            y: Ivl::from(foot.y + off),
            z: Ivl::from(foot.z + off),
        };
        let mut ask = |off: f64, t: f64| {
            let clear = blend
                .strip_clears(&k, 0, &mut strip, at(off), Ivl::from(t), 1e-6)
                .unwrap();
            let made = strip.covers.iter().filter(|c| c.is_some()).count();
            (clear, made, strip.covers.len())
        };
        let (inside, made, all) = ask(0.0, lo);
        assert!(all > 1, "{all}");
        assert_eq!((inside, made), (Some(false), 1), "a point in the strip");
        let past = hi + (hi - lo);
        assert_eq!(ask(1000.0, past), (Some(false), 1, all), "past the joint");
        assert_eq!(ask(1000.0, lo), (Some(true), all, all), "a point off it");
    }

    /// A side's proof is not empty. In a square corner between two planes the first side's
    /// feet at a leg of 5 are proved between three of its stations, one piece between each
    /// two (a straight joint on a plane, [`FootBlend::long_piece`]). With the last station's
    /// foot moved onto the other branch (across the edge, on the plane's continuation) they
    /// are not: a piece stays unproved, a miss, not a pass. And a station of the net is
    /// solved from the proved pieces: it has the feet a search finds, and with a side's
    /// pieces moved off the foot that side's foot is a defect, never "no toe".
    #[test]
    fn a_foot_on_the_other_branch_is_not_proved() {
        use super::{FootStation, LegLaw, Miss, MissKind, SideMiss};
        use crate::kernel::{Kernel, KernelOptions};
        let k = Kernel::new(&KernelOptions::default());
        let (blend, [lo, hi]) = square_corner(&k);
        let legs = [5.0, 5.0];
        let law = LegLaw::whole(legs);
        let mut stations: Vec<FootStation> = Vec::new();
        for share in [0.0, 0.25, 0.5] {
            let t = lo + share * (hi - lo);
            let made = blend.side_station(&k, 0, t, 5.0, stations.last()).unwrap();
            stations.push(made.unwrap());
        }
        let work = blend.side_work(&k, 0, law, &stations).unwrap().unwrap();
        let proved = blend.prove_work(&k, 0, law, work).unwrap();
        // the joint is straight on a plane: each stretch between stations is one piece
        let pieces = proved.as_ref().map(|p| (p.pieces.len(), p.halvings));
        assert!(pieces.is_ok_and(|n| n == (2, 0)), "{proved:?}");
        let last = stations.last_mut().unwrap();
        let [foot, _] = last.feet;
        last.feet = [last.root - (foot - last.root); 2];
        let work = blend.side_work(&k, 0, law, &stations).unwrap().unwrap();
        let moved = blend.prove_work(&k, 0, law, work).unwrap();
        assert!(matches!(moved, Err(SideMiss::Unproved { .. })), "{moved:?}");
        // a station of the net takes its feet from the proved pieces: the feet a search
        // finds, where the pieces are the proof's
        let mut proof = blend.prove_segment(&k, legs, [lo, hi]).unwrap();
        let forms = blend.proof_forms(&k).unwrap();
        let t = lo + 0.37 * (hi - lo);
        let searched = blend.try_station(&k, t, legs, None).unwrap().unwrap();
        let made = blend
            .proved_station(&k, t, legs, (&forms, &proof.sides), None)
            .unwrap()
            .unwrap();
        for (foot, want) in made.feet.iter().zip(searched.feet) {
            assert!(foot.distance(want) < 1e-9, "{foot:?} {want:?}");
        }
        // with the first side's pieces moved off the foot, its foot is not the proved one: a
        // defect of that side, not "no toe at the leg"
        for piece in &mut proof.sides[0] {
            piece.path.mid = piece.path.mid.map(|x| x + 1.0);
        }
        let off = blend
            .proved_station(&k, t, legs, (&forms, &proof.sides), None)
            .unwrap();
        match off {
            Err(Miss::Foot { side: 0, kind, .. }) => assert_ne!(kind, MissKind::NoToe, "{off:?}"),
            _ => panic!("{off:?}"),
        }
    }

    /// "No toe at the leg" is decided against the leg at the station (#23874): in a tapered
    /// end's zone the leg law's, not the weld's. The square corner's first face ends 40 from
    /// the root (its box). A solve at the middle of the joint that did not converge, with a
    /// leg of 45, is "no toe" for the whole leg; in a taper whose tip is the joint's end the
    /// leg there is 22.5, which the face reaches, so the miss stays a solve that did not
    /// converge. Near the zone's whole section the leg, 42.75, is past the face again: "no
    /// toe". The reach's work list polls the kernel's token before each cell, and a cancel
    /// met while a shaped end's zones are cut stops the toes' laws instead of skipping the span.
    #[test]
    fn no_toe_in_a_tapered_end_is_decided_at_the_station_s_leg() {
        use super::{BeadEnd, FootRamp, LegLaw, Miss, MissKind};
        use crate::geom::extent3d::Extent3d;
        use crate::geom::vector3d::Point3;
        use crate::kernel::{CancelToken, Kernel, KernelOptions};
        use crate::SolidError;
        let k = Kernel::new(&KernelOptions::default());
        let (mut blend, [lo, hi]) = square_corner(&k);
        blend.boxes = [
            Some(Extent3d::from_points(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(40.0, 0.0, 10.0),
            )),
            None,
        ];
        let at = |share: f64| lo + share * (hi - lo);
        let missed = |t: f64| Miss::Foot {
            t,
            side: 0,
            kind: MissKind::NotConverged {
                residual: 1.0,
                step: 1.0,
                tolerance: 1e-9,
            },
        };
        let no_toe = |law: LegLaw, t: f64| {
            let decided = blend.decided(&k, missed(t), &[], law).unwrap();
            matches!(
                decided,
                Miss::Foot {
                    kind: MissKind::NoToe,
                    ..
                }
            )
        };
        let whole = LegLaw::whole([45.0; 2]);
        assert!(no_toe(whole, at(0.5)), "the whole leg is past the face");
        let taper = LegLaw {
            legs: [45.0; 2],
            ramp: Some(FootRamp {
                full: lo,
                tip: hi,
                shape: BeadEnd::Taper,
            }),
        };
        assert!(!no_toe(taper, at(0.5)), "the face reaches the leg there");
        assert!(no_toe(taper, at(0.05)), "the leg near the whole section");
        // the reach stops at its next cell when cancelled
        let polls = own_polls(|k| blend.reach_below(k, 0, at(0.5), 45.0));
        assert!(polls > 0, "the reach's work list does not poll");
        // a cancel in a tapered end's span is reported, at every poll the laws make
        let ends = [BeadEnd::Taper; 2];
        let counting = CancelToken::after_polls(u64::MAX);
        let mut k = Kernel::new(&KernelOptions::default());
        k.set_cancel_token(counting.clone());
        let laws = blend.toe_laws(&k, [4.0; 2], &[], ends).unwrap();
        assert!(!laws.is_empty(), "the tapered ends make no zones");
        let total = counting.polls().unwrap();
        assert!(total > 0, "the laws do not poll");
        for limit in 1..=total {
            let mut k = Kernel::new(&KernelOptions::default());
            k.set_cancel_token(CancelToken::after_polls(limit));
            let stopped = blend.toe_laws(&k, [4.0; 2], &[], ends);
            assert!(
                stopped.as_ref().is_err_and(SolidError::is_cancelled),
                "poll {limit}: {stopped:?}"
            );
        }
    }
}

/// The most times [`FootBlend::prove_work`] halves a piece to prove a foot over it: five take a
/// piece of [`PIECE_OF_LEG`] to a 128th of the leg, the finest piece proved before pieces
/// started at a quarter of a leg (an eighth, halved four times).
const PROOF_HALVINGS: usize = 5;

/// The longest piece [`FootBlend::side_work`] cuts for a foot's proof, as a share of
/// the smaller leg (the root's travel over it). A piece that is not proved is halved
/// ([`PROOF_HALVINGS`]), so a longer first piece proves no less, only in fewer boxes where the
/// toe runs along the joint as smoothly as the root does: a bead round a 30 mm rod proved its
/// feet in 512 chains from pieces of an eighth of the leg and in 264 from a quarter. Half a
/// leg proved fewer still, but a station's foot solved from so long a piece's path near the end
/// of its face no longer converged at a leg the search names as fitting (a rod's bead at the
/// rod's height), so a quarter it is.
const PIECE_OF_LEG: f64 = 0.25;

/// The mark in a side's work list ([`SideWork`]) of a whole stretch between two stations
/// tried as one piece ([`FootBlend::long_piece`]), or of a piece of it longer than
/// [`PIECE_OF_LEG`] ([`FootBlend::long_cuts`]); not proved, it is cut into pieces of
/// [`PIECE_OF_LEG`] ([`FootBlend::cut_stretch`]), never halved.
const LONG_PIECE: usize = usize::MAX;

/// How near a long piece on a curved joint ([`FootBlend::long_cuts`]) comes to the longest whose
/// chain can start: the share of [`CHAIN_FIRST`] of the leg that [`ROOT_GAP`] times the arc's rise
/// over it takes. The gap is enclosed up to a tenth larger than that rise (a quarter circle as a
/// rational curve), and the pieces are of one parameter length, not of one length: chosen, not
/// derived. A piece still too long is only cut.
const LONG_GAP: f64 = 0.75;

/// The least share of the weld's legs a shaped end's zone is proved at
/// ([`LegLaw::proved`]): nearer the tip the feet close on the root, and the pieces (a share
/// of the leg) on nothing.
const PROOF_LEG_SHARE: f64 = 0.25;

/// The most pieces [`FootBlend::side_work`] cuts one stretch between two stations into.
const MAX_PIECES: f64 = 1024.0;

/// The most times [`FootBlend::prove_rise`] halves a piece of the joint to prove the rise's
/// sign over it: its first pieces are the segment's own stretches, far longer than a foot's
/// (which are a share of the leg), and a halving costs two enclosures of a normal. Ten take
/// a piece to a thousandth of its length. Chosen, not derived.
const RISE_HALVINGS: usize = 10;

/// The first of [`FootBlend::prove_chain`]'s steps up the leg ends at this share of it: one
/// eighth of the leg.
const CHAIN_FIRST: f64 = 0.125;

/// Each of [`FootBlend::prove_chain`]'s further steps ends this many times as far from the
/// root as it starts: a step of one quarter of its distance. Over a step the distance from the
/// root (`|w|`, which `G₂` sets) changes by that share, and the box's centred form spreads its
/// rate in `ρ` by it; steps of an equal share of the leg would spread it by a half next to
/// the first, where Krawczyk's test fails (by the quarter, 10 steps up the leg).
const CHAIN_GROWTH: f64 = 1.25;

/// The most times [`FootBlend::prove_chain`] halves one of its steps up the leg where its
/// test fails (the first step toward the root, or a box of the climb, each its own count):
/// four, as a piece along the joint was halved before its first pieces were half a leg. Near
/// the root a step's box
/// spans a fair part of a small tube's turn, which a test over the whole step can fail on.
const CHAIN_HALVINGS: usize = 4;

/// How far from the root [`FootBlend::prove_chain`] starts, in bounds on the gap between the
/// support's point on the root's path and the root: there the gap moves the branch's direction
/// by at most one part in this many (the root itself is known no closer than that gap).
const ROOT_GAP: f64 = 64.0;

/// The most Krawczyk steps one of [`FootBlend::prove_piece`]'s or [`FootBlend::prove_chain`]'s
/// boxes gets ([`krawczyk_about`]): twice `geom::krawczyk`'s, as it widens one unknown at a time.
const CHAIN_KRAWCZYK_STEPS: usize = 16;

/// The most cells [`FootBlend::reach_below`] encloses before it gives up proving that a
/// face's section stays within a leg (chosen: a refusal's cost, not a bound of the method).
const REACH_CELLS: usize = 1 << 16;

/// The smallest cell [`FootBlend::reach_below`] cuts to, as a share of the support's domain
/// in each direction (chosen).
const REACH_SMALLEST: f64 = 1e-6;

/// How far past the root and past the foot (or the longer leg) the box a section is read in
/// reaches ([`ProofSupport::section_turns`]), as a share of the leg: the ring of cells
/// [`FootBlend::sheets_clear`] has to set aside lies in it. Wider, the turn of a wall that
/// curves grows; narrower, the cells do. Chosen; no answer rests on it but by the proof.
const SHEET_MARGIN: f64 = 0.125;

/// The most cells [`FootBlend::sheets_clear`] encloses for each piece of the joint before it
/// gives up (chosen: some 150 a piece are used on walls that curve gently).
const SHEET_CELLS: usize = 1 << 12;

/// The smallest cell [`FootBlend::sheets_clear`] cuts to, as a share of the box the section is
/// read in (chosen).
const SHEET_SMALLEST: f64 = 1.0 / 256.0;

/// Where a support's section was read over a piece of the joint
/// ([`ProofSupport::section_turns`]): the box of the form's parameters, and a direction from
/// the root that all of the corner between the two feet lies ahead in.
#[derive(Debug, Clone, Copy)]
struct SectionRound {
    held: [Ivl; 2],
    ahead: Vec3,
}

/// `v` as an enclosure of itself.
fn fixed(v: Vec3) -> crate::blend::fillet_section::series::V3<Ivl> {
    crate::blend::fillet_section::series::V3 {
        x: Ivl::from(v.x),
        y: Ivl::from(v.y),
        z: Ivl::from(v.z),
    }
}

/// A support's NURBS form, for the feet's proof: its data, the surface over it (to place a
/// foot on the form, whose parameters differ from an analytic support's own), its natural
/// domain, and its period in u and v where it is periodic.
///
/// The form of a procedural blend is its net, which lies within its bound of the face. `near`
/// says that this is at most the bead's own fit tolerance ([`WELD_FIT_TOLERANCE`]): an arc
/// proved clear of the net is then clear of the face to within the net's bound, no more than the
/// bead itself is made to. Every other form is near its surface (a ball patch's net lies on its
/// ball to rounding).
struct ProofSupport {
    cn: crate::blend::fillet_section::station::Nurbs,
    form: Surface,
    domain: Extent2d,
    period: [Option<f64>; 2],
    near: bool,
}

impl ProofSupport {
    /// The form of `surface`, or `None` where it has none (the proof is then not made).
    fn of(k: &Kernel, surface: &Surface) -> Result<Option<Self>> {
        use crate::blend::fillet_section::station::{as_b_spline, Nurbs};
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::surface::surface::SurfaceKind;
        let near = match surface.kind_with_nurb(k)? {
            SurfaceKind::ProceduralBlend(blend) => blend.bound() <= WELD_FIT_TOLERANCE,
            _ => true,
        };
        let Some(b) = as_b_spline(k, surface)? else {
            return Ok(None);
        };
        let cn = Nurbs::of(&b)?;
        let form = Surface::from(b.into_owned());
        let domain = form.natural_uv_domain_with_nurb(k)?;
        let (lo, hi) = (domain.min(), domain.max());
        let period = [
            form.is_periodic(k, &domain, SurfParamType::U)?
                .then_some(hi.x - lo.x),
            form.is_periodic(k, &domain, SurfParamType::V)?
                .then_some(hi.y - lo.y),
        ];
        Ok(Some(Self {
            cn,
            form,
            domain,
            period,
            near,
        }))
    }

    /// The parameters of `point` (on the support) on the form, near `near`.
    fn place(&self, k: &Kernel, point: Point3, near: Option<Point2>) -> Result<Option<Point2>> {
        dropped(k, &self.form, &self.domain, point, near)
    }

    /// `uv` moved by whole periods to the side of a seam that `near` is on.
    fn unwrapped(&self, uv: Point2, near: Point2) -> Point2 {
        let unwrap = |x: f64, n: f64, p: Option<f64>| match p {
            Some(p) if p > 0.0 => x + p * ((n - x) / p).round(),
            _ => x,
        };
        let [pu, pv] = self.period;
        Point2::new(unwrap(uv.x, near.x, pu), unwrap(uv.y, near.y, pv))
    }

    /// The form's partials to order `lk` over the box `x`, enclosed: the box cut at the knot
    /// lines inside the knots' range, each part on its own polynomial piece
    /// (`nurbs_partials_over_piece`), and the hull. Past the range, in a periodic direction
    /// the box is moved by whole periods into it and, where it runs across the seam, cut
    /// there (the surface is the same on both sides); in another direction the part past the
    /// range is on the end piece continued (`station::Nurbs`: a plane goes on as the plane),
    /// where the station's Newton found its foot too. The form is continuous across its inner
    /// knot lines, which order 1 needs for the mean-value form (`geom::krawczyk`). `None`
    /// where the box spans a period or a piece's enclosure fails.
    fn partials(
        &self,
        x: [Ivl; 2],
        lk: usize,
    ) -> Result<Option<crate::blend::fillet_section::station::Partials<Ivl>>> {
        self.partials_shifted(x, lk, None)
    }

    /// [`ProofSupport::partials`] of the form moved by `−about` where given: the partials of
    /// `S − about` (`nurbs_partials_over_piece_about`), those of order above 0 the same as
    /// `S`'s. About a point near the box they are far narrower on a rational form far from the
    /// origin (T348): the quotient's terms are of the size of `S − about`, not of `S`'s
    /// distance from the origin.
    fn partials_shifted(
        &self,
        x: [Ivl; 2],
        lk: usize,
        about: Option<[f64; 3]>,
    ) -> Result<Option<crate::blend::fillet_section::station::Partials<Ivl>>> {
        use crate::blend::fillet_section::certificate::{
            knot_cuts, nurbs_partials_over_piece, partials_hull,
        };
        use crate::geom::nurbs_enclosure::nurbs_partials_over_piece_about;
        let cn = &self.cn;
        // one direction's parts with their pieces: (from, to, piece)
        let parts = |iv: Ivl,
                     knots: &[f64],
                     p: usize,
                     n: usize,
                     period: Option<f64>|
         -> Result<Option<Vec<(f64, f64, usize)>>> {
            let (Some(&first), Some(&last)) = (knots.get(p), knots.get(n)) else {
                return Ok(None);
            };
            let mut ranges = vec![(iv.lo, iv.hi)];
            if let Some(per) = period.filter(|per| *per > 0.0) {
                if iv.lo < first || iv.hi > last {
                    if iv.hi - iv.lo >= per {
                        return Ok(None);
                    }
                    let shift = -per * ((iv.lo - first) / per).floor();
                    let (a, b) = (iv.lo + shift, iv.hi + shift);
                    ranges = if b <= last {
                        vec![(a, b)]
                    } else {
                        vec![(a, last), (first, b - per)]
                    };
                }
            }
            let mut out = Vec::new();
            for (a, b) in ranges {
                if a < first {
                    out.push((a, b.min(first), p));
                }
                let (ca, cb) = (a.max(first), b.min(last));
                if ca <= cb {
                    match knot_cuts(knots, p, n, ca, cb, 0) {
                        Ok(c) => out.extend(c),
                        Err(e) if e.is_cancelled() => return Err(e),
                        Err(_) => return Ok(None),
                    }
                }
                if b > last {
                    out.push((a.max(last), b, n.saturating_sub(1)));
                }
            }
            Ok(Some(out))
        };
        let [xu, xv] = x;
        let [pu, pv] = self.period;
        let (Some(us), Some(vs)) = (
            parts(xu, &cn.u, cn.p, cn.nu, pu)?,
            parts(xv, &cn.v, cn.q, cn.nv, pv)?,
        ) else {
            return Ok(None);
        };
        let mut out = None;
        for &(a0, a1, ku) in &us {
            for &(b0, b1, kv) in &vs {
                let part = match about {
                    None => nurbs_partials_over_piece(cn, ku, kv, a0, a1, b0, b1, lk),
                    Some(o) => nurbs_partials_over_piece_about(cn, ku, kv, a0, a1, b0, b1, lk, o),
                };
                let part = match part {
                    Ok(p) => p,
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => return Ok(None),
                };
                out = Some(match out {
                    None => part,
                    Some(h) => partials_hull(h, &part, lk),
                });
            }
        }
        Ok(out)
    }
}

impl ProofSupport {
    /// How far the support's section turns round a foot `F` in the station's plane, for every
    /// parameter in `t`: with `[root, toe]` the boxes of the form's parameters the root and
    /// the foot are in, `across` a vector from `F` towards the other foot, `leg` the foot's
    /// leg and `reach` the longer of the two, the tangents of half the largest angles by which
    /// the line from `F` to another point of the section leans off the section's tangent at
    /// `F`: towards the bead (the side `across` points to, about the side of the root) and
    /// away from it. The points are all those of the section whose parameters lie in the box
    /// given back: the root's and the foot's boxes, carried on past the foot to `reach`, and
    /// [`SHEET_MARGIN`] of the leg round them.
    ///
    /// The box is convex, so for a point `S` of the section in it `S − F = A du + B dv`, `A`
    /// and `B` the form's partials averaged along the segment between their parameters, each
    /// in its own enclosure over the box. Both points lie in the station's plane, so
    /// `A·e′ du + B·e′ dv = 0`, and the line runs along `B − A (B·e′ / A·e′)` (or with the two
    /// exchanged). In the frame `t₀` (the tangent), `b₀` (towards the root), `n₀` (towards the
    /// bead) that has a slope `m` of `n₀` over `b₀`. The tangent at `F` has the slope of the
    /// partials there. For slopes `m₁` and `m₂` in the plane square to `e′ ∥ T = (1, τ₁, τ₂)`
    /// the angle from the first to the second has the tangent `|T| (m₂ − m₁) / d`, with
    /// `d = 1 + m₁ m₂ + (τ₁ + τ₂ m₁)(τ₁ + τ₂ m₂)`, and half an angle's tangent is at most half
    /// its tangent. No curvature is asked, and no smoothness across a knot line. `None` where a
    /// slope is not enclosed or an angle reaches a right one.
    ///
    /// # Errors
    ///
    /// Those of the enclosures.
    fn section_turns(
        &self,
        leader: &crate::blend::fillet_section::certificate::NurbsCurve,
        t: [f64; 2],
        [root, toe]: [[Ivl; 2]; 2],
        across: Vec3,
        [leg, reach]: [f64; 2],
    ) -> Result<Option<([f64; 2], [Ivl; 2])>> {
        use crate::blend::fillet_section::certificate::curve_derivs_over_about;
        use crate::blend::fillet_section::interval::round_up;
        use crate::blend::fillet_section::series::V3;
        let [lo, hi] = t;
        let Some(about) = joint_point(leader, 0.5 * (lo + hi))? else {
            return Ok(None);
        };
        let over = curve_derivs_over_about(leader, Ivl::new(lo, hi), 1, None, about)?;
        let Some(&e1) = over.get(1) else {
            return Ok(None);
        };
        let Some(at) = self.partials_shifted(toe, 1, Some(about))? else {
            return Ok(None);
        };
        let (su, sv) = (at.at(1, 0), at.at(0, 1));
        let [foot, du, dv, along] = [at.at(0, 0), su, sv, e1].map(|v| ivl_mid(v).0);
        // the frame, in floats: any near these would do, square to each other to rounding
        let Ok(t0) = along.unitize() else {
            return Ok(None);
        };
        let n = du.cross(dv);
        let n = n - t0 * n.dot(t0);
        let Ok(n0) = (if n.dot(across) < 0.0 { n * -1.0 } else { n }).unitize() else {
            return Ok(None);
        };
        // (`foot` is taken from the joint's point)
        let b = n0.cross(t0);
        let b0 = if b.dot(foot) > 0.0 { b * -1.0 } else { b };
        let (t0, b0, n0) = (fixed(t0), fixed(b0), fixed(n0));
        // the box: a direction of the form at a time
        let (dlo, dhi) = (self.domain.min(), self.domain.max());
        let [pu, pv] = self.period;
        let held = |r: Ivl, f: Ivl, d: Vec3, period: Option<f64>, (a, b): (f64, f64)| {
            let past = r.mid() + (f.mid() - r.mid()) * (reach / leg);
            let margin = SHEET_MARGIN * leg / d.length();
            let (lo, hi) = (r.lo.min(f.lo), r.hi.max(f.hi));
            let (from, to) = (lo.min(past) - margin, hi.max(past) + margin);
            if period.is_some() {
                Ivl::new(from, to)
            } else {
                Ivl::new(from.max(a).min(lo), to.min(b).max(hi))
            }
        };
        let ([ru, rv], [fu, fv]) = (root, toe);
        let held = [
            held(ru, fu, du, pu, (dlo.x, dhi.x)),
            held(rv, fv, dv, pv, (dlo.y, dhi.y)),
        ];
        if !held.iter().all(|x| x.is_finite()) {
            return Ok(None);
        }
        let Some(round) = self.partials_shifted(held, 1, Some(about))? else {
            return Ok(None);
        };
        // the slope of a line of the plane, the partial that runs more along the joint taken
        // out of the other
        let by_u = du.dot(along).abs() * dv.length() >= dv.dot(along).abs() * du.length();
        let slope = |su: V3<Ivl>, sv: V3<Ivl>| -> Option<Ivl> {
            let (a, b) = if by_u { (su, sv) } else { (sv, su) };
            let ratio = apart(idot(b, e1), idot(a, e1))?;
            let part = |v: V3<Ivl>| idot(b, v) - idot(a, v) * ratio;
            apart(part(n0), part(b0))
        };
        let (Some(m1), Some(m2)) = (slope(su, sv), slope(round.at(1, 0), round.at(0, 1))) else {
            return Ok(None);
        };
        let rate = idot(e1, t0);
        let (Some(t1), Some(t2)) = (apart(idot(e1, b0), rate), apart(idot(e1, n0), rate)) else {
            return Ok(None);
        };
        let one = Ivl::from(1.0);
        let run = one + m1 * m2 + (t1 + t2 * m1) * (t1 + t2 * m2);
        let rise = (one + t1 * t1 + t2 * t2).sqrt() * (m2 - m1);
        let acute = run.lo > 0.0;
        if !acute {
            return Ok(None);
        }
        let turn = rise / run;
        // (a trillionth for the frame's own rounding)
        let turns = [turn.hi, -turn.lo].map(|x| round_up(0.5 * x.max(0.0) + 1e-12));
        Ok(turn.is_finite().then_some((turns, held)))
    }
}

/// `a / b`, or `None` where `b` may be 0.
fn apart(a: Ivl, b: Ivl) -> Option<Ivl> {
    (b.lo > 0.0 || b.hi < 0.0).then(|| a / b)
}

/// The joint's point at `t`, the point the feet's proofs enclose the joint and the support
/// about (T348): their `S − e` is then `(S − o) − (e − o)`, whose enclosures are of the size of
/// the leg, not of the joint's distance from the origin. About the origin they widened with
/// that distance until a joint far from it ran out of halvings ("the blend could not be
/// certified within its tolerance in the work allowed"). `None` where it is not finite.
///
/// # Errors
///
/// As [`curve_derivs_over`](crate::blend::fillet_section::certificate::curve_derivs_over).
fn joint_point(
    leader: &crate::blend::fillet_section::certificate::NurbsCurve,
    t: f64,
) -> Result<Option<[f64; 3]>> {
    use crate::blend::fillet_section::certificate::curve_derivs_over;
    let Some(o) = curve_derivs_over(leader, Ivl::from(t), 0, None)?
        .first()
        .copied()
    else {
        return Ok(None);
    };
    let about = [o.x.mid(), o.y.mid(), o.z.mid()];
    Ok(about.iter().all(|c| c.is_finite()).then_some(about))
}

/// `w`, its rate `w′` along the path, `S_u` and `S_v`, and `w` at the piece's middle, as
/// [`FootBlend::prove_piece`] encloses them over a piece.
type Centred = (
    crate::blend::fillet_section::series::V3<Ivl>,
    crate::blend::fillet_section::series::V3<Ivl>,
    crate::blend::fillet_section::series::V3<Ivl>,
    crate::blend::fillet_section::series::V3<Ivl>,
    crate::blend::fillet_section::series::V3<Ivl>,
);

/// Whether a pair of the joint's own edge holds no point of the strip's band
/// ([`FootBlend::strip_off_faces`]): `m` the box of `e′` over the hull of the two pieces and
/// `d` the box of `e′` over the joint's piece. Where `m·d > 0`, `(e(τ) − e(t))·e′(t)` is zero at
/// `τ = t` only, the root. The edge's tolerance is not asked: the root is on that edge whatever it
/// is. (Asked, an edge and a face loose to 0.005 mm together sent every pair to the generic proof,
/// which halved the whole joint down to the margin.)
fn joint_pair_clears(
    m: crate::blend::fillet_section::series::V3<Ivl>,
    d: crate::blend::fillet_section::series::V3<Ivl>,
) -> bool {
    let md = idot(m, d).lo;
    md > 0.0 && md.is_finite()
}

/// A curve's derivatives over `s`, its point taken from `about`: the quotient about the curve's
/// own point at the middle of `s`, so that no width comes of how far `about` is. Taken about a
/// point a leg off the joint, a round joint's pieces were halved some twenty times finer.
///
/// # Errors
///
/// Those of the enclosure.
fn curve_over(
    curve: &crate::blend::fillet_section::certificate::NurbsCurve,
    s: Ivl,
    ld: usize,
    about: [f64; 3],
) -> Result<Vec<crate::blend::fillet_section::series::V3<Ivl>>> {
    use crate::blend::fillet_section::series::{v_sub, V3};
    let mut d =
        crate::blend::fillet_section::certificate::curve_derivs_over_centred(curve, s, ld, None)?;
    if let Some(c) = d.first_mut() {
        let [x, y, z] = about.map(Ivl::from);
        *c = v_sub(*c, V3 { x, y, z });
    }
    Ok(d)
}

/// The box of a curve over `[a, b]`.
///
/// # Errors
///
/// Those of the enclosure.
fn point_over(
    curve: &crate::blend::fillet_section::certificate::NurbsCurve,
    a: f64,
    b: f64,
) -> Result<crate::blend::fillet_section::series::V3<Ivl>> {
    curve_over(curve, Ivl::new(a, b), 0, [0.0; 3])?
        .first()
        .copied()
        .ok_or_else(|| defect("a curve's box over a piece of its own range came back empty"))
}

/// The least and the greatest distance of the points `c(τ)` of an edge's piece from their
/// stations' roots `e(t*(τ))`: `w` that offset at the piece's middle and over it, `c` the edge's
/// `c′` at the middle, `c′` and `c″` over it, `e` the joint's `e′` and `e″` over the stations, `h`
/// the piece less its middle. `f = |w|²` to second order: as `w·e′ = 0` at a station,
/// `f′ = 2 w·c′` and `½ f″ = w′·c′ + w·c″`, where with `q = w·e″ / |e′|²` (below 1 where the
/// station is the only one)
/// `w′·c′ = |c′ × e′|² / |e′|² − (c′·e′)² / |e′|² · q / (1 − q)`: for a rim round the joint's own
/// axis two parts that cancel, each no wider than the leg makes it.
fn station_distance(
    [wm, w]: [crate::blend::fillet_section::series::V3<Ivl>; 2],
    [c1m, c1, c2]: [crate::blend::fillet_section::series::V3<Ivl>; 3],
    [e1, e2]: [crate::blend::fillet_section::series::V3<Ivl>; 2],
    h: Ivl,
) -> [f64; 2] {
    use crate::blend::fillet_section::series::V3;
    let square = |v: V3<Ivl>| v.x.square() + v.y.square() + v.z.square();
    let speed = square(e1);
    let q = idot(w, e2) / speed;
    let turned = square(icross(c1, e1)) / speed;
    let along = idot(c1, e1).square() / speed;
    let bend = turned - along * (q / (Ivl::from(1.0) - q)) + idot(w, c2);
    let f = square(wm) + Ivl::from(2.0) * idot(wm, c1m) * h + bend * h.square();
    if !f.is_finite() {
        return [0.0, f64::INFINITY];
    }
    [
        f.lo.max(0.0).sqrt() * (1.0 - 4.0 * f64::EPSILON),
        f.hi.max(0.0).sqrt() * (1.0 + 4.0 * f64::EPSILON),
    ]
}

/// `a . b` in intervals.
fn idot(
    a: crate::blend::fillet_section::series::V3<Ivl>,
    b: crate::blend::fillet_section::series::V3<Ivl>,
) -> Ivl {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// `a - b` in intervals.
fn isub(
    a: crate::blend::fillet_section::series::V3<Ivl>,
    b: crate::blend::fillet_section::series::V3<Ivl>,
) -> crate::blend::fillet_section::series::V3<Ivl> {
    crate::blend::fillet_section::series::V3 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
    }
}

/// `a × b` in intervals.
fn icross(
    a: crate::blend::fillet_section::series::V3<Ivl>,
    b: crate::blend::fillet_section::series::V3<Ivl>,
) -> crate::blend::fillet_section::series::V3<Ivl> {
    crate::blend::fillet_section::series::V3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

/// A Taylor model in the leader's parameter over a part of a piece
/// ([`crate::blend::fillet_section::taylor_model`]), as the fillet's feet take them.
type Ft = crate::blend::fillet_section::feet_tm::Ft;

/// A vector of [`Ft`]s.
type Ft3 = crate::blend::fillet_section::series::V3<Ft>;

/// `a - b` of vectors of models.
fn ft_sub(a: &Ft3, b: &Ft3) -> Ft3 {
    crate::blend::fillet_section::series::V3 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
    }
}

/// `a . b` of vectors of models.
fn ft_dot(a: &Ft3, b: &Ft3) -> Ft {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// `a × b` of vectors of models.
fn ft_cross(a: &Ft3, b: &Ft3) -> Ft3 {
    crate::blend::fillet_section::series::V3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

/// The polynomial pieces of a form's direction that the interval `x` of its parameter
/// reaches, each with the whole periods that move `x` onto it: the spans of `knots` (degree
/// `p`, `n` control points) that meet `x`, widened by a thousand-millionth of the knots'
/// range for the rounding of the comparisons. In a periodic direction `x` is moved into the
/// range and cut at the seam; in another the end spans go on past the range (the form is
/// its end piece continued there). `None` where `x` is not finite or spans a period.
fn cells(
    x: Ivl,
    knots: &[f64],
    p: usize,
    n: usize,
    period: Option<f64>,
) -> Option<Vec<(f64, usize)>> {
    let (&first, &last) = (knots.get(p)?, knots.get(n)?);
    let pad = 1e-9 * (last - first);
    let (lo, hi) = (x.lo - pad, x.hi + pad);
    let usable = lo.is_finite() && hi.is_finite() && lo <= hi && first < last;
    if !usable {
        return None;
    }
    let ranges = match period.filter(|per| *per > 0.0) {
        Some(per) => {
            if hi - lo >= per {
                return None;
            }
            let shift = -per * ((lo - first) / per).floor();
            let (a, b) = (lo + shift, hi + shift);
            if b <= last {
                vec![(a, b, shift)]
            } else {
                vec![(a, last, shift), (first, b - per, shift - per)]
            }
        }
        None => vec![(lo, hi, 0.0)],
    };
    let mut out = Vec::new();
    for (a, b, shift) in ranges {
        for k in p..n {
            let (&from, &to) = (knots.get(k)?, knots.get(k + 1)?);
            if from < to && (k == p || from <= b) && (k + 1 == n || to >= a) {
                out.push((shift, k));
            }
        }
    }
    Some(out)
}

/// One support's side of [`least_bound`]: its form's data, its periods in u and v, and its
/// leg.
struct BoundSide<'a> {
    cn: &'a crate::blend::fillet_section::station::Nurbs,
    period: [Option<f64>; 2],
    leg: f64,
}

/// A piece of the joint for [`least_bound`]: the leader's parameters `from..to` and each
/// foot's path, proved over it ([`FootBlend::prove_piece`]).
struct BoundPiece {
    from: f64,
    to: f64,
    paths: [PiecePath; 2],
    /// How far each support's section turns round its foot over the piece, towards the bead
    /// and away from it ([`FootBlend::turn_pieces`]: the tangents of half the angles); 0 where
    /// the angle at the foot alone bounds the arc ([`FootBlend::arc_unproved`]).
    turns: [[f64; 2]; 2],
}

/// The steps of Newton's method [`foot_on_cell`] takes for the path's polynomial.
const TUBE_POLISH: usize = 3;

/// The steps of Krawczyk's operator [`foot_on_cell`] narrows the path's tube by.
const TUBE_STEPS: usize = 3;

/// One support's foot over a part of a proved piece, on one polynomial piece `cell` of its
/// form (in u and in v: the whole periods to it and its span, [`cells`]): the foot and the
/// form's normal `S_u × S_v` at it as Taylor models in the leader's parameter over the
/// part, valid for every parameter of the part at which the foot lies on that piece
/// (continued, the piece is not the form elsewhere). Empty where the foot lies on it at no
/// parameter of the part; `None` where nothing is enclosed.
///
/// The piece's proof holds the foot within `held` of the straight path `line` at every
/// parameter. On the cell the foot is a root of the cell's own equations, `w·e' = 0` and
/// `|w|² = z²` with `w = S - e`, smooth there. A polynomial `P` near that root's path is
/// taken by `polish` of Newton's steps from the line (on the models' middles: any polynomial
/// would do, and with no step it is the line; [`TUBE_POLISH`] in use).
/// Then, with `Y` the Jacobian's inverse at the part's middle and `R` a box with the foot in
/// `P + R`: by the mean value `x - P = -Y G(P) + (I - Y J)(x - P)` for a root `x`, `J` the
/// Jacobian somewhere between `P` and `x`, so the foot is in `P + (D + C R)`, `D` the range
/// of `-Y G(P)` over the part and `C` that of `I - Y J` over the part and the box `R` with 0
/// (`P` itself need not be in `P + R`, and the mean value's point lies between the two),
/// both from models along `P` (the form's partials by
/// [`crate::blend::fillet_section::feet_tm::nurbs_partials_tm`], which keeps what moves
/// together along the joint together). `R` starts as the proved box about the line and is
/// narrowed so [`TUBE_STEPS`] times; a step that leaves nothing shows the cell has no root
/// there. No existence is claimed here: the piece's proof gives it.
fn foot_on_cell(
    side: &BoundSide<'_>,
    cell: [(f64, usize); 2],
    line: [Ft; 2],
    held: [Ivl; 2],
    e: &Ft3,
    e1: &Ft3,
    polish: usize,
) -> Result<Option<Vec<(Ft3, Ft3)>>> {
    use crate::blend::fillet_section::feet_tm::nurbs_partials_tm;
    let [(shift_u, ku), (shift_v, kv)] = cell;
    // onto the cell: the periods are floats, so each to a few of its last places
    let moved = |m: Ft, s: f64| {
        let slack = 1e-15 * s.abs();
        m.add_ivl(Ivl::new(s - slack, s + slack))
    };
    let [line_u, line_v] = line;
    let (line_u, line_v) = (moved(line_u, shift_u), moved(line_v, shift_v));
    let zz = Ivl::from(side.leg) * Ivl::from(side.leg);
    let (two, minus) = (Ivl::from(2.0), Ivl::from(-1.0));
    // the form's point and first partials on the cell at the models `u` and `v`
    let form = |u: Ft, v: Ft, order: usize| match nurbs_partials_tm(side.cn, ku, kv, u, v, order) {
        Ok(p) => Ok(Some((p.at(0, 0), p.at(1, 0), p.at(0, 1)))),
        Err(error) if error.is_cancelled() => Err(error),
        Err(_) => Ok(None),
    };
    // the equations, and their Jacobian by rows
    let equations = |s: &Ft3| {
        let w = ft_sub(s, e);
        [ft_dot(&w, e1), ft_dot(&w, &w).add_ivl(minus * zz)]
    };
    let jacobian = |s: &Ft3, su: &Ft3, sv: &Ft3| {
        let w = ft_sub(s, e);
        [
            [ft_dot(su, e1), ft_dot(sv, e1)],
            [ft_dot(&w, su).scale(two), ft_dot(&w, sv).scale(two)],
        ]
    };
    let Some((s, su, sv)) = form(line_u.mid_poly(), line_v.mid_poly(), 1)? else {
        return Ok(None);
    };
    let middle = |m: Ft| m.c.first().map_or(f64::NAN, |c| c.mid());
    let [[a, b], [c, d]] = jacobian(&s, &su, &sv).map(|row| row.map(middle));
    let det = a * d - b * c;
    let regular = det.is_finite() && det != 0.0;
    if !regular {
        return Ok(None);
    }
    let [[y11, y12], [y21, y22]] =
        [[d / det, -b / det], [-c / det, a / det]].map(|row| row.map(Ivl::from));
    // -Y g
    let step = |g: [Ft; 2]| {
        let [g1, g2] = g;
        [
            (g1.scale(y11) + g2.scale(y12)).scale(minus),
            (g1.scale(y21) + g2.scale(y22)).scale(minus),
        ]
    };
    let mut poly = [line_u.mid_poly(), line_v.mid_poly()];
    for _ in 0..polish {
        let [pu, pv] = poly;
        let Some((s, ..)) = form(pu, pv, 0)? else {
            return Ok(None);
        };
        let [du, dv] = step(equations(&s));
        poly = [(pu + du).mid_poly(), (pv + dv).mid_poly()];
    }
    let [pu, pv] = poly;
    let Some((s, ..)) = form(pu, pv, 0)? else {
        return Ok(None);
    };
    let [du, dv] = step(equations(&s)).map(|m| m.range());
    let [held_u, held_v] = held;
    let mut tube = [
        (line_u - pu).range() + held_u,
        (line_v - pv).range() + held_v,
    ];
    let meet = |k: Ivl, x: Ivl| {
        let (lo, hi) = (k.lo.max(x.lo), k.hi.min(x.hi));
        (lo <= hi).then_some(Ivl::new(lo, hi))
    };
    let one = Ft::constant(Ivl::from(1.0));
    // the box with 0: the mean value's Jacobian is taken between `P` and the root
    let with_zero = |r: Ivl| Ivl::new(r.lo.min(0.0), r.hi.max(0.0));
    for _ in 0..TUBE_STEPS {
        let [ru, rv] = tube;
        let Some((s, su, sv)) = form(pu.with_rem(with_zero(ru)), pv.with_rem(with_zero(rv)), 1)?
        else {
            return Ok(None);
        };
        let [[j11, j12], [j21, j22]] = jacobian(&s, &su, &sv);
        // I - Y J over the tube
        let c11 = (one - (j11.scale(y11) + j21.scale(y12))).range();
        let c12 = (j12.scale(y11) + j22.scale(y12)).scale(minus).range();
        let c21 = (j11.scale(y21) + j21.scale(y22)).scale(minus).range();
        let c22 = (one - (j12.scale(y21) + j22.scale(y22))).range();
        let (Some(nu), Some(nv)) = (
            meet(du + c11 * ru + c12 * rv, ru),
            meet(dv + c21 * ru + c22 * rv, rv),
        ) else {
            return Ok(Some(Vec::new()));
        };
        tube = [nu, nv];
    }
    let [ru, rv] = tube;
    let Some((s, su, sv)) = form(pu.with_rem(ru), pv.with_rem(rv), 1)? else {
        return Ok(None);
    };
    Ok(Some(vec![(s, ft_cross(&su, &sv))]))
}

/// The bound on the sagitta an enclosure is asked for ([`toe_bound_over`]), `c` the chord
/// and `beta` the angle at a foot between the chord and the face's direction towards the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArcBound {
    /// A concave arc's: `(c / 2) tan(beta / 2)`.
    Concave,
    /// The planar bead's convex bound, `(c / 2) tan((pi - beta) / 2)`: the arc may lean back
    /// over the face past its toe. On a straight edge between two planes only.
    Lean,
    /// A convex arc's overhang bound, `(c / 2) tan((pi / 2 - beta) / 2)`: the arc leaves the
    /// toe on the root's side of the face's normal there. Not above 0 where the toe is square
    /// or obtuse.
    Overhang,
}

/// The bound [`least_bound`] encloses: `arc`'s on the whole arc (`half` `None`), or on half
/// `half`'s sagitta, [`half_bound`]'s: `arc`'s law at that half's own foot over the half-chord
/// `c / 2` (half the whole chord's bound there, exactly), the other face's line at the other
/// foot ([`other_face_over`]) and the capped half circle, a little under `c / 4` (the piece's
/// weight at least [`MIN_HALF_WEIGHT`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BoundLaw {
    arc: ArcBound,
    half: Option<usize>,
}

impl From<ArcBound> for BoundLaw {
    fn from(arc: ArcBound) -> Self {
        Self { arc, half: None }
    }
}

/// A lower end, over a part, of the rest of a half's bound ([`BoundLaw`]) beside its own toe's,
/// and an upper end of it at the part's middle: the least of the other face's bound
/// ([`crate::surface::procedural_blend::bead::other_face_bound`], `(1 + sqrt 2)^2 (c / 4)
/// tan(gamma / 2)` for a concave half, at `pi - gamma` for a convex one, `gamma` the angle at
/// the other foot `other` between the chord and the line to the root `root`, `cos(gamma)`
/// enclosed as the chord's cosine to that line) and its one piece's,
/// [`crate::surface::procedural_blend::bead::half_circle_bound`] (`c / 4` times
/// `sqrt((1 - w) / (1 + w))`, `w` the floor [`MIN_HALF_WEIGHT`]; `foot` the half's own foot;
/// models over the part as in [`toe_bound_over`]). `None` where either is not enclosed.
///
/// The last argument is how far the other face's section turns round its foot, towards the bead and
/// away from it ([`BoundPiece::turns`]). The line to the root lies somewhere between the two, so
/// `gamma` (`pi - gamma`) is made less by both together; `None` where they reach a half turn.
fn other_face_over(
    foot: &Ft3,
    other: &Ft3,
    root: &Ft3,
    arc: ArcBound,
    [towards_bead, away]: [f64; 2],
) -> Option<(f64, f64)> {
    let chord = ft_sub(foot, other);
    let to_root = ft_sub(root, other);
    let cc = ft_dot(&chord, &chord);
    let lengths = (cc * ft_dot(&to_root, &to_root)).sqrt_tm();
    let cos = ft_dot(&chord, &to_root) / lengths;
    let one = Ft::constant(Ivl::from(1.0));
    let tan_half = if arc == ArcBound::Concave {
        ((one - cos) / (one + cos)).sqrt_tm()
    } else {
        ((one + cos) / (one - cos)).sqrt_tm()
    };
    let tan_half = if towards_bead == 0.0 && away == 0.0 {
        tan_half
    } else {
        let (a, b) = (Ivl::from(towards_bead), Ivl::from(away));
        let rest = Ivl::from(1.0) - a * b;
        let under_half_turn = rest.lo > 0.0;
        if !under_half_turn {
            return None;
        }
        let by = Ft::constant((a + b) / rest);
        (tan_half - by) / (one + tan_half * by)
    };
    let quarter = cc.sqrt_tm().scale(Ivl::from(0.25));
    // (1 + sqrt 2)^2 = 3 + 2 sqrt 2, enclosed
    let factor = Ivl::from(3.0) + Ivl::from(2.0) * Ivl::from(2.0).sqrt();
    let line = quarter.scale(factor) * tan_half;
    let (one, floor) = (Ivl::from(1.0), Ivl::from(MIN_HALF_WEIGHT));
    let piece = quarter.scale(((one - floor) / (one + floor)).sqrt());
    let (line_lower, line_upper) = (line.range().lo, line.at(0.0).hi);
    let (piece_lower, piece_upper) = (piece.range().lo, piece.at(0.0).hi);
    let enclosed = [line_lower, line_upper, piece_lower, piece_upper]
        .iter()
        .all(|x| x.is_finite());
    enclosed.then_some((line_lower.min(piece_lower), line_upper.min(piece_upper)))
}

/// A lower end, over a part, of the bound `arc` on `|sagitta|` at the foot `foot`
/// ([`ArcBound`]), and an upper end of it at the part's middle (`other` the other foot,
/// `normal` its support's normal at the foot, `root` and `tangent` the leader's point and
/// derivative, all models over the part), with `cos(beta)` the chord's cosine to the face's
/// direction towards the root in the station's plane, `tan²(beta / 2) = (1 - cos) / (1 +
/// cos)` and `tan((pi / 2 - beta) / 2) = (1 - tan(beta / 2)) / (1 + tan(beta / 2))`. `None`
/// where that direction's side or the result is not enclosed. An overhang bound's lower end
/// is not above 0 where the toe is square or obtuse somewhere on the part.
///
/// A concave arc, and a convex one at its overhang bound, is bounded so only where the other
/// foot lies off the support's tangent plane at the foot, on the bead's side of it
/// ([`FootBlend::arc_unproved`], which reads that at the check stations, on a plane too):
/// here the chord's product with `normal` is enclosed away from 0 over the part, or the part
/// is not enclosed. The parts of a span cover it and each holds its ends, so the other foot
/// crosses no tangent plane between two check stations and lies on the side it lies on at
/// them, the bead's.
///
/// `turn` is how far the support's section turns round the foot ([`BoundPiece::turns`],
/// `x = tan(τ / 2)` for each): a concave arc's angle is then `beta - τ`, an overhang bound's
/// `beta + τ`, by `tan(a ± b) = (tan a ± tan b) / (1 ∓ tan a tan b)`; a convex arc has
/// the whole section on the root's side of the chord (`beta - τ` above 0) or is not enclosed;
/// and either has the section beyond the foot off the chord (`beta` and the turn away from the
/// bead below a half turn together: `1 - tan a tan b` above 0) or is not enclosed.
fn toe_bound_over(
    foot: &Ft3,
    other: &Ft3,
    normal: &Ft3,
    root: &Ft3,
    tangent: &Ft3,
    arc: ArcBound,
    [towards_bead, away]: [f64; 2],
) -> Option<(f64, f64)> {
    let chord = ft_sub(other, foot);
    if arc != ArcBound::Lean {
        let off = ft_dot(&chord, normal).range();
        let clear = off.lo > 0.0 || off.hi < 0.0;
        if !clear {
            return None;
        }
    }
    let along = ft_cross(normal, tangent);
    let side = ft_dot(&along, &ft_sub(root, foot)).range();
    // the face's direction towards the root is `along` or its opposite
    let towards = if side.lo > 0.0 {
        Ivl::from(1.0)
    } else if side.hi < 0.0 {
        Ivl::from(-1.0)
    } else {
        return None;
    };
    let cc = ft_dot(&chord, &chord);
    let lengths = (cc * ft_dot(&along, &along)).sqrt_tm();
    let cos = ft_dot(&chord, &along).scale(towards) / lengths;
    let one = Ft::constant(Ivl::from(1.0));
    let half = cc.sqrt_tm().scale(Ivl::from(0.5));
    // beyond the foot the section stays on its own side of the chord
    if arc != ArcBound::Lean && away != 0.0 {
        let tan_half = ((one - cos) / (one + cos)).sqrt_tm();
        let short = one - tan_half * Ft::constant(Ivl::from(away));
        let off_chord = short.range().lo > 0.0;
        if !off_chord {
            return None;
        }
    }
    // `tan(beta / 2)`, moved by a turn `x`
    let turned = |x: f64| {
        let tan_half = ((one - cos) / (one + cos)).sqrt_tm();
        if x == 0.0 {
            return tan_half;
        }
        let by = Ft::constant(Ivl::from(x));
        (tan_half + by) / (one - tan_half * by)
    };
    let bound = match arc {
        ArcBound::Concave => half * turned(-towards_bead),
        ArcBound::Lean => half * ((one + cos) / (one - cos)).sqrt_tm(),
        ArcBound::Overhang => {
            let rootward = towards_bead == 0.0 || turned(-towards_bead).range().lo > 0.0;
            if !rootward {
                return None;
            }
            let tan_half = turned(away);
            half * ((one - tan_half) / (one + tan_half))
        }
    };
    let (lower, upper) = (bound.range().lo, bound.at(0.0).hi);
    (lower.is_finite() && upper.is_finite()).then_some((lower, upper))
}

/// [`least_bound`] over the part `from..to` of `piece`: a lower end of the bound over the
/// part, and an upper end of the bound at some parameter of it (infinite where none is
/// known). `None` where it is not enclosed.
///
/// The leader and each foot are Taylor models over the part, which lies on one polynomial
/// piece of the leader (a part across one of its knots is not enclosed). Where a foot's box
/// reaches more than one polynomial piece of its form (a knot line), it is enclosed on each
/// ([`foot_on_cell`]), each enclosure valid where the foot lies on that piece, and the
/// lower end is the least over them: nothing is assumed of the form across the line.
fn part_bound(
    piece: &BoundPiece,
    sides: &[BoundSide<'_>; 2],
    leader: &crate::blend::fillet_section::certificate::NurbsCurve,
    from: f64,
    to: f64,
    law: impl Into<BoundLaw>,
) -> Result<Option<(f64, f64)>> {
    use crate::blend::fillet_section::feet_tm::curve_derivs_tm;
    use crate::blend::fillet_section::interval::round_up;
    use crate::blend::fillet_section::station::span;
    let law = law.into();
    let arc = law.arc;
    let at = 0.5 * (from + to);
    let delta = round_up((to - at).max(at - from));
    let usable = at.is_finite() && delta.is_finite() && delta > 0.0;
    if !usable {
        return Ok(None);
    }
    // the leader's polynomial piece the part starts on, and the part inside it (the end pieces
    // go on past the knots' range): the stations hold the leader's knots but for those next
    // to the interval's ends (`FootBlend::breaks`), and `least_bound` cuts the pieces at
    // every one
    // (the piece at the part's start, not at its middle: the middle of a part a float wide
    // is one of its ends, and at a knot `span` takes the piece after it)
    let on = span(&leader.u, leader.p, leader.n, from);
    let after_start = on == leader.p || leader.u.get(on).is_some_and(|&start| start <= from);
    let before_end = on + 1 == leader.n || leader.u.get(on + 1).is_some_and(|&end| to <= end);
    if !(after_start && before_end) {
        return Ok(None);
    }
    let derivatives = match curve_derivs_tm(leader, at, delta, 1, on) {
        Ok(d) => d,
        Err(error) if error.is_cancelled() => return Err(error),
        Err(_) => return Ok(None),
    };
    let (Some(e), Some(e1)) = (derivatives.first(), derivatives.get(1)) else {
        return Ok(None);
    };
    // the paths are about the piece's middle
    let offset = Ivl::from(at) - Ivl::from(0.5 * (piece.from + piece.to));
    let half = Ivl::from(delta);
    let mut feet: [Vec<(Ft3, Ft3)>; 2] = [Vec::new(), Vec::new()];
    for ((side, path), found) in sides.iter().zip(&piece.paths).zip(feet.iter_mut()) {
        let line = [0, 1].map(|i: usize| {
            let (mid, slope) = (
                path.mid.get(i).copied().unwrap_or(f64::NAN),
                path.slope.get(i).copied().unwrap_or(f64::NAN),
            );
            let slope = Ivl::from(slope);
            Ft::from_poly(
                &[Ivl::from(mid) + slope * offset, slope * half],
                Ivl::from(0.0),
            )
        });
        let ([line_u, line_v], [held_u, held_v], [period_u, period_v]) =
            (line, path.held, side.period);
        let cn = side.cn;
        let (Some(us), Some(vs)) = (
            cells(line_u.range() + held_u, &cn.u, cn.p, cn.nu, period_u),
            cells(line_v.range() + held_v, &cn.v, cn.q, cn.nv, period_v),
        ) else {
            return Ok(None);
        };
        if us.len() * vs.len() > 4 {
            return Ok(None);
        }
        for &cu in &us {
            for &cv in &vs {
                let Some(on_cell) =
                    foot_on_cell(side, [cu, cv], line, path.held, e, e1, TUBE_POLISH)?
                else {
                    return Ok(None);
                };
                found.extend(on_cell);
            }
        }
    }
    let [feet1, feet2] = &feet;
    let [turn1, turn2] = piece.turns;
    let (mut lower, mut upper) = (f64::INFINITY, f64::INFINITY);
    for (foot1, normal1) in feet1 {
        for (foot2, normal2) in feet2 {
            let (Some((lower1, upper1)), Some((lower2, upper2))) = (
                toe_bound_over(foot1, foot2, normal1, e, e1, arc, turn1),
                toe_bound_over(foot2, foot1, normal2, e, e1, arc, turn2),
            ) else {
                return Ok(None);
            };
            let Some(i) = law.half else {
                lower = lower.min(lower1).min(lower2);
                upper = upper.min(upper1).min(upper2);
                continue;
            };
            // half `i`: its own foot's bound over the half-chord, the other face's line and
            // the capped half circle (the piece's weight at least `MIN_HALF_WEIGHT`); both
            // feet's own bounds enclosed, so each foot's side is decided and each support's
            // tangent plane cleared, as for the arc
            let ((own_lower, own_upper), foot, other, turn) = if i == 0 {
                ((lower1, upper1), foot1, foot2, turn2)
            } else {
                ((lower2, upper2), foot2, foot1, turn1)
            };
            let Some((rest_lower, rest_upper)) = other_face_over(foot, other, e, arc, turn) else {
                return Ok(None);
            };
            lower = lower.min(0.5 * own_lower).min(rest_lower);
            upper = upper.min(0.5 * own_upper).min(rest_upper);
        }
    }
    // an upper end is the bound at the middle only where each foot lies on one piece there
    if feet1.len() != 1 || feet2.len() != 1 {
        upper = f64::INFINITY;
    }
    Ok(lower.is_finite().then_some((lower, upper)))
}

/// A lower end of the bound on `|sagitta|` over the pieces `pieces` of a joint, and the middle
/// of the part it was found on. Each piece is cut at the leader's knots inside it and its
/// bound enclosed over each part ([`part_bound`]). A part's upper end is the bound at its
/// middle, so no less than the least bound; it is known only where each foot lies on one
/// polynomial piece of its form there. A part whose lower end is further than [`BOUND_SHARE`]
/// below the least upper end found is halved and enclosed again: only the parts near the
/// least bound are cut fine, and where an upper end is known and no limit runs out the lower
/// end is within that share of the least bound. Where none is known (a foot along a knot
/// line of its form) nothing is halved for closeness, and the lower end is as far below as
/// the parts' enclosures are wide. A part is halved [`BOUND_HALVINGS`] times at most, and no
/// more once [`BOUND_PARTS`] parts a piece are enclosed; the lower end is then further below,
/// and still one. A half that is not enclosed keeps the lower end of the part it was cut
/// from, which holds over it. A part never enclosed is halved too; `Err` with the reason
/// where one still is not after the halvings, or there is no piece.
fn least_bound(
    pieces: &[BoundPiece],
    sides: &[BoundSide<'_>; 2],
    leader: &crate::blend::fillet_section::certificate::NurbsCurve,
    law: impl Into<BoundLaw>,
    poll: &dyn Fn() -> Result<()>,
) -> Result<std::result::Result<(f64, f64), &'static str>> {
    let law = law.into();
    // (piece, from, to, halvings, the lower end of the part it was cut from)
    let mut work: Vec<(&BoundPiece, f64, f64, usize, Option<f64>)> = Vec::new();
    for piece in pieces {
        let mut from = piece.from;
        for &knot in leader.u.iter().filter(|&&x| piece.from < x && x < piece.to) {
            if knot > from {
                work.push((piece, from, knot, 0, None));
                from = knot;
            }
        }
        work.push((piece, from, piece.to, 0, None));
    }
    let mut open: Vec<(&BoundPiece, f64, f64, usize, f64)> = Vec::new();
    // the least lower end and the middle of its part, and the least upper end
    let (mut least, mut upper) = ((f64::INFINITY, f64::NAN), f64::INFINITY);
    let mut parts = 0_usize;
    while !work.is_empty() {
        while let Some((piece, from, to, depth, parent)) = work.pop() {
            poll()?;
            parts += 1;
            let mid = 0.5 * (from + to);
            if let Some((lower, above)) = part_bound(piece, sides, leader, from, to, law)? {
                upper = upper.min(above);
                // (no lower than the part it was cut from, whose lower end holds here too)
                let lower = parent.map_or(lower, |kept| lower.max(kept));
                open.push((piece, from, to, depth, lower));
            } else if let Some(kept) = parent {
                if kept < least.0 {
                    least = (kept, mid);
                }
            } else if depth >= BOUND_HALVINGS {
                return Ok(Err(
                    "the bound is not enclosed over a part of the joint after the halvings",
                ));
            } else {
                work.push((piece, from, mid, depth + 1, None));
                work.push((piece, mid, to, depth + 1, None));
            }
        }
        let spent = parts >= BOUND_PARTS * pieces.len();
        for (piece, from, to, depth, lower) in std::mem::take(&mut open) {
            let near = upper.is_infinite() || lower >= upper - BOUND_SHARE * upper.abs();
            let mid = 0.5 * (from + to);
            if spent || depth >= BOUND_HALVINGS || near {
                if lower < least.0 {
                    least = (lower, mid);
                }
            } else {
                work.push((piece, from, mid, depth + 1, Some(lower)));
                work.push((piece, mid, to, depth + 1, Some(lower)));
            }
        }
    }
    Ok(if least.0.is_finite() {
        Ok(least)
    } else {
        Err("the joint has no piece to enclose the bound over")
    })
}

/// How close below the least bound over a joint [`least_bound`] comes, as a share of it,
/// where it knows the bound at some parameter and no limit runs out.
const BOUND_SHARE: f64 = 1e-4;

/// The most times [`least_bound`] halves a part of a piece.
const BOUND_HALVINGS: usize = 12;

/// The most parts [`least_bound`] encloses before it stops halving those that are enclosed,
/// for each piece of the joint (a joint takes a few a piece).
const BOUND_PARTS: usize = 16;

/// The path a foot's piece is proved about ([`FootBlend::prove_piece`]): `x(t) = mid + slope
/// (t − t̃) + δ` on the support's form, `t̃` the piece's middle, and the box of `δ` Krawczyk's
/// test ran on, in which the foot is the only point for every `t` of the piece.
#[derive(Debug, Clone, Copy)]
struct PiecePath {
    mid: [f64; 2],
    slope: [f64; 2],
    region: [Ivl; 2],
    /// The box of `δ` the test proved the foot in for every `t` of the piece (inside
    /// `region`, and far narrower).
    held: [Ivl; 2],
}

/// Krawczyk's test about `mid` (`geom::krawczyk`'s operator), its preconditioner the
/// Jacobian's middle there inverted: the box proved to hold a root, and the box it is the
/// only one in. The first box is `geom::krawczyk`'s (twice Newton's step about `mid`); a box
/// not proved is widened only in the unknowns whose operator leaves it, so an unknown that is
/// already held is not widened with the others: near the root the chain's two unknowns are
/// known to very different widths (along the joint to the gap's share, across it to its
/// square), and the uniform widening of `geom::krawczyk` grows the first without end. A foot on
/// a free-curve wall ([`FootBlend::prove_piece`]) is the same: its place along the curve is held
/// at once, and widening it moves the height's image faster than the height's box grows.
///
/// # Errors
///
/// Those of `value` and `jacobian`.
fn krawczyk_about(
    mid: [f64; 2],
    value: &dyn Fn([Ivl; 2]) -> Result<Option<[Ivl; 2]>>,
    jacobian: &dyn Fn([Ivl; 2]) -> Result<Option<[[Ivl; 2]; 2]>>,
) -> Result<Option<([Ivl; 2], [Ivl; 2])>> {
    use crate::blend::fillet_section::interval::round_up;
    use crate::geom::krawczyk::{contraction, inverse_of_columns2, k_operator};
    let at = mid.map(Ivl::from);
    let (Some(j), Some(f)) = (jacobian(at)?, value(at)?) else {
        return Ok(None);
    };
    let middle = j.map(|col| col.map(Ivl::mid));
    let Some(c) = inverse_of_columns2(&middle) else {
        return Ok(None);
    };
    let mut radius = [0.0_f64; 2];
    for ((r, row), m) in radius.iter_mut().zip(&c).zip(&mid) {
        let cf = row
            .iter()
            .zip(&f)
            .fold(Ivl::from(0.0), |s, (&ci, &fi)| s + Ivl::from(ci) * fi);
        *r = round_up(2.0 * cf.mag() + 1e-12 * (1.0 + m.abs()));
    }
    for _ in 0..CHAIN_KRAWCZYK_STEPS {
        if radius.iter().any(|r| !r.is_finite()) {
            return Ok(None);
        }
        let [m0, m1] = mid;
        let [r0, r1] = radius;
        let y = [Ivl::new(m0 - r0, m0 + r0), Ivl::new(m1 - r1, m1 + r1)];
        let Some([[a, b], [cc, d]]) = jacobian(y)? else {
            return Ok(None);
        };
        // by rows: the first equation's partials, then the second's
        let (cm, _) = contraction(&c, &[[a, cc], [b, d]]);
        let k = k_operator(&mid, &c, &f, &cm, &y);
        let held = [0, 1].map(|i| match (k.get(i), y.get(i)) {
            (Some(ki), Some(yi)) => ki.lo > yi.lo && ki.hi < yi.hi,
            _ => false,
        });
        if held.iter().all(|h| *h) {
            let [k0, k1] = k;
            let [y0, y1] = y;
            return Ok(Some((
                [
                    Ivl::new(k0.lo.max(y0.lo), k0.hi.min(y0.hi)),
                    Ivl::new(k1.lo.max(y1.lo), k1.hi.min(y1.hi)),
                ],
                y,
            )));
        }
        for (((r, ki), m), h) in radius.iter_mut().zip(&k).zip(&mid).zip(held) {
            if !h {
                let reach = (ki.lo - m).abs().max((ki.hi - m).abs());
                *r = round_up(1.5 * reach.max(*r) + 1e-12 * (1.0 + m.abs()));
            }
        }
    }
    Ok(None)
}

/// A proved piece of a foot ([`FootBlend::prove_piece`]): the box of its parameters on the
/// support's form over the whole piece, `w = S − e` there in its centred form, and the path
/// it was proved about.
type ProvedPiece = (
    [Ivl; 2],
    crate::blend::fillet_section::series::V3<Ivl>,
    PiecePath,
);

/// What [`FootBlend::prove_feet`] proved over a segment, each side's own counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FeetProof {
    /// The pieces the feet were proved over: each side's own pieces, added (a side whose
    /// support has no NURBS form is not proved and has none).
    pub pieces: usize,
    /// The halvings they took.
    pub halvings: usize,
    /// The chains from the root to the toe proved (`FootBlend::prove_chain`): one per piece.
    pub chains: usize,
    /// The stations the two sides' proofs started from, and the middles of the pieces they
    /// halved.
    pub stations: usize,
}

/// A piece of the leader one side's foot is proved over ([`FootBlend::prove_work`]), `from`
/// to `to`, and the path it is proved about: the foot's place on the support's form for
/// every parameter of the piece.
#[derive(Debug, Clone, Copy)]
struct SidePiece {
    from: f64,
    to: f64,
    path: PiecePath,
}

/// What [`FootBlend::prove_side`] proved of one side over a segment: its pieces in order
/// along the leader, the halvings they took, and the stations it started from with the
/// middles of the pieces halved.
#[derive(Debug, Clone, Default)]
struct SideProof {
    pieces: Vec<SidePiece>,
    halvings: usize,
    stations: usize,
}

/// What `FootBlend::prove_segment` proved over a segment: the counts
/// ([`FootBlend::prove_feet`] gives them), and each side's proved pieces in order along the
/// leader (none for a side whose support has no form).
#[derive(Debug, Clone, Default)]
struct SegmentProof {
    counts: FeetProof,
    sides: [Vec<SidePiece>; 2],
}

/// What a station of a segment's net solves its feet from: the supports' forms
/// ([`FootBlend::proof_forms`]) and each side's proved pieces ([`SegmentProof`]).
type ProvedFeet<'a> = (&'a [Option<ProofSupport>; 2], &'a [Vec<SidePiece>; 2]);

/// Why one side's feet are not proved over a segment ([`FootBlend::prove_side`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum SideMiss {
    /// One of the side's own stations is not made: where and why.
    Foot { t: f64, kind: MissKind },
    /// A piece stays unproved after its halvings. `graze` is the end of that piece at which
    /// the foot's equations are near singular, where one is (the leg's circle grazes the
    /// face's section there: the two toes on it meet).
    Unproved {
        halvings: usize,
        stations: usize,
        graze: Option<f64>,
    },
}

/// One side's pieces still to prove over a segment ([`FootBlend::side_work`]): each with its
/// two ends' stations and the times it was halved, the last of the list the first along the
/// leader; and the stations the side started from.
type SideWork = (Vec<(FootStation, FootStation, usize)>, usize);

/// The pieces of a side's proof worked out on other threads before their turn, in order
/// ([`FootBlend::chains_ahead`]): the work each one's feet counted, its path where its chain is
/// proved with the work that counted, and the guess its feet leave for the next piece.
type ChainsAhead = std::collections::VecDeque<(
    Counted,
    (Result<Option<PiecePath>>, Counted),
    Option<Point2>,
)>;

/// The fewest pieces or spans worth working out beside each other: below, handing them over costs
/// about what it saves (a chain takes about a millisecond, a piece's series a fifth of one).
const AHEAD_FROM: usize = 8;

impl FootBlend {
    /// Proves the feet at the legs `legs` over the segment `segment` of the leader (a piece
    /// the bead is built in, [`FootBlend::segments_of`]): each side on its own
    /// ([`FootBlend::prove_side`]), then the corner's rise ([`FootBlend::prove_rise`]). The
    /// proof is the definition's, not the net's: it reads the blend, the legs and the
    /// segment and nothing else (not the net's stations, its tolerance or the sagitta), so
    /// the build, a size's search ([`FootBlend::leg_fit`], [`FootBlend::sagitta_that_fits`])
    /// and a record's rebuild ([`FootBlendDefinition::rebuild`]) run the same proof on the
    /// same segment and agree on it.
    ///
    /// # Errors
    ///
    /// Native invalid input for a leg that is not finite and positive, and where the rise is
    /// proved of two signs (an outside or a tangent stretch of the edge). For a side not
    /// proved: the refusal of a station of its own that is not made (no toe at the leg, with
    /// a leg proved on that side or with no size; a Newton that does not converge; a
    /// defect); where a piece stays unproved after its halvings, no toe at the leg in the
    /// same way where the foot's equations are near singular at an end of the piece, else
    /// [`BlendFailure::NotCertified`]. [`BlendFailure::NotCertified`] too where the rise's
    /// sign is not decided over a piece of the joint. Those of the evaluations.
    pub fn prove_feet(&self, k: &Kernel, legs: [f64; 2], segment: [f64; 2]) -> Result<FeetProof> {
        Ok(self.prove_segment(k, legs, segment)?.counts)
    }

    /// [`FootBlend::prove_feet`], with each side's proved pieces: a segment's net solves its
    /// stations' feet from them ([`FootBlend::piece_foot`]).
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::prove_feet`].
    fn prove_segment(&self, k: &Kernel, legs: [f64; 2], segment: [f64; 2]) -> Result<SegmentProof> {
        self.prove_law(k, LegLaw::whole(legs), segment)
    }

    /// [`FootBlend::prove_segment`] under the leg law `law`: the weld's legs, or in a shaped
    /// end's zone the legs falling to the tip. A zone's feet are proved over the part of it
    /// [`LegLaw::proved`] gives, each piece's leg enclosed between its ends' (the law is
    /// monotone along a zone, so the test holds for every leg between), and without the
    /// chains from the root (the leg changes over a piece: the feet alone are proved); the
    /// rise is proved over all of the zone. With the weld's legs it is
    /// [`FootBlend::prove_segment`] itself.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::prove_feet`].
    fn prove_law(&self, k: &Kernel, law: LegLaw, segment: [f64; 2]) -> Result<SegmentProof> {
        crate::profile::profile_scope!(k, "weld::foot::prove_law");
        let legs = law.legs;
        check_legs(legs)?;
        let within = law.proved(segment);
        // both sides' stations first, then their pieces: a station that is not made (a leg
        // too large, with its size; a solve that does not converge) is refused before a
        // piece that is not proved. Each side's stations and pieces are its own either way
        let mut works = Vec::new();
        for i in 0..self.sides.len() {
            match self.side_pieces(k, i, law, within)? {
                Ok(work) => works.push(work),
                Err(miss) => return Err(self.side_refusal(k, i, miss, segment, law)?),
            }
        }
        let mut proof = SegmentProof::default();
        for (i, work) in works.into_iter().enumerate() {
            match self.prove_work(k, i, law, work)? {
                Ok(side) => {
                    proof.counts.pieces += side.pieces.len();
                    proof.counts.halvings += side.halvings;
                    // (a zone's pieces are proved without their chains)
                    if law.ramp.is_none() {
                        proof.counts.chains += side.pieces.len();
                    }
                    proof.counts.stations += side.stations;
                    if let Some(pieces) = proof.sides.get_mut(i) {
                        *pieces = side.pieces;
                    }
                }
                Err(miss) => return Err(self.side_refusal(k, i, miss, segment, law)?),
            }
        }
        self.prove_rise(k, segment)?;
        Ok(proof)
    }

    /// The refusal of support `i`'s feet not proved over `segment` for `miss`.
    fn side_refusal(
        &self,
        k: &Kernel,
        i: usize,
        miss: SideMiss,
        segment: [f64; 2],
        law: LegLaw,
    ) -> Result<SolidError> {
        let within = core::slice::from_ref(&segment);
        match miss {
            SideMiss::Foot { t, kind } => {
                self.law_refusal(k, Miss::Foot { t, side: i, kind }, within, law)
            }
            SideMiss::Unproved { graze: Some(t), .. } => {
                let kind = MissKind::NoToe;
                self.law_refusal(k, Miss::Foot { t, side: i, kind }, within, law)
            }
            SideMiss::Unproved {
                halvings,
                stations,
                graze: None,
            } => Ok(SolidError::blend(
                OP,
                BlendFailure::NotCertified { halvings, stations },
            )),
        }
    }

    /// Proves support `i`'s feet at the legs `legs` over the segment `segment`, on its own:
    /// its stations and pieces ([`FootBlend::side_pieces`]), then the proof of each piece
    /// ([`FootBlend::prove_work`]). Nothing of the other side is made or read but its leg, as
    /// a length (the pieces are a share of the smaller leg), so this side's verdict does not
    /// turn on the other's; and it builds no refusal, so a leg's search can ask it at every
    /// trial ([`FootBlend::leg_fit`]). What it reads is the segment, the side and the legs
    /// alone: run again with the same three it gives the same answer, which is how the
    /// build ([`FootBlend::prove_feet`]) and a size's search agree.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn prove_side(
        &self,
        k: &Kernel,
        i: usize,
        legs: [f64; 2],
        segment: [f64; 2],
    ) -> Result<std::result::Result<SideProof, SideMiss>> {
        let law = LegLaw::whole(legs);
        match self.side_pieces(k, i, law, segment)? {
            Ok(work) => self.prove_work(k, i, law, work),
            Err(miss) => Ok(Err(miss)),
        }
    }

    /// Support `i`'s stations at its leg of `legs` at the segment's
    /// [`FootBlend::proof_stations`] (each from the one before, [`FootBlend::side_station`]),
    /// and its pieces between them ([`FootBlend::side_work`]); or the station of its own
    /// that is not made.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn side_pieces(
        &self,
        k: &Kernel,
        i: usize,
        law: LegLaw,
        segment: [f64; 2],
    ) -> Result<std::result::Result<SideWork, SideMiss>> {
        let [a, b] = segment;
        let mut solved: Vec<FootStation> = Vec::new();
        for t in self.proof_stations(a, b)? {
            let Some(z) = law.leg(i, t) else {
                return Err(defect(
                    "a side's proof was asked for a support that is not one of the blend's two",
                ));
            };
            match self.side_station(k, i, t, z, solved.last())? {
                Ok(s) => solved.push(s),
                Err(kind) => return Ok(Err(SideMiss::Foot { t, kind })),
            }
        }
        self.side_work(k, i, law, &solved)
    }

    /// Support `i`'s pieces between its stations `solved` (consecutive, in order along the
    /// leader, side `i`'s of each solved at its leg of `legs`): each stretch between two
    /// stations cut into pieces no longer than a share of the smaller leg ([`PIECE_OF_LEG`]:
    /// over a piece the toe moves along the joint as the root does, and the box encloses the
    /// two apart, so the Jacobian's spread grows with the piece's length over the leg),
    /// except a straight stretch on a plane, first tried whole ([`FootBlend::long_piece`]), and a
    /// gently curved one, first tried in longer pieces ([`FootBlend::long_cuts`]). The
    /// pieces' ends are side `i`'s own stations; one that is not made is the miss.
    ///
    /// # Errors
    ///
    /// Native invalid input for a leg that is not finite and positive; those of the
    /// evaluations.
    fn side_work(
        &self,
        k: &Kernel,
        i: usize,
        law: LegLaw,
        solved: &[FootStation],
    ) -> Result<std::result::Result<SideWork, SideMiss>> {
        if law.legs.get(i).is_none() {
            return Err(defect(
                "a side's proof was asked for a support that is not one of the blend's two",
            ));
        }
        let mut work: Vec<(FootStation, FootStation, usize)> = Vec::new();
        for (&a, &b) in solved.iter().zip(solved.iter().skip(1)) {
            if self.long_piece(i, law, &a, &b) {
                work.push((a, b, LONG_PIECE));
                continue;
            }
            let long = self.long_cuts(k, law, &a, &b)?;
            let mut cut = self.cut_stretch(k, i, law, a, b, long)?;
            // (a station between two long pieces not made: from nearer ones, as without them)
            if long.is_some() && cut.is_err() {
                cut = self.cut_stretch(k, i, law, a, b, None)?;
            }
            match cut {
                Ok(pieces) => work.extend(pieces),
                Err(miss) => return Ok(Err(miss)),
            }
        }
        work.reverse();
        Ok(Ok((work, solved.len())))
    }

    /// Whether the stretch from `a` to `b` (side `i`'s stations) is first tried as one piece
    /// ([`LONG_PIECE`]): the leader straight between them (both tangents along the chord),
    /// support `i` a plane and the weld's legs (no shaped end's zone). There the foot runs
    /// parallel to the root, the centred form's rate nearly vanishes, and the piece's length
    /// does not spread the Jacobian. A guess only: the piece is proved or cut as
    /// [`FootBlend::cut_stretch`] cuts it, so what is proved does not rest on it.
    fn long_piece(&self, i: usize, law: LegLaw, a: &FootStation, b: &FootStation) -> bool {
        use crate::surface::surface::p2::SurfaceKind;
        let plane = self
            .sides
            .get(i)
            .is_some_and(|side| matches!(side.surface.kind(), SurfaceKind::Plane(_)));
        let chord = b.root - a.root;
        let length = chord.length();
        let along = |tangent: Vec3| (tangent.dot(chord).abs() - length).abs() <= 1e-9 * length;
        plane && law.ramp.is_none() && length > 0.0 && along(a.tangent) && along(b.tangent)
    }

    /// Into how many pieces the stretch from `a` to `b` is first cut where the joint curves gently
    /// enough for pieces longer than a share of the leg ([`PIECE_OF_LEG`]); `None` where it does not,
    /// or in a shaped end's zone. What limits a piece there is the joint's rise over its chord,
    /// `l^2 / 8 r` for a piece `l` long at the radius `r`: [`FootBlend::prove_chain`] starts
    /// [`ROOT_GAP`] times that gap from the root, below [`CHAIN_FIRST`] of the leg. `r` is the
    /// smaller of the stretch's two halves', each its chord over the difference of its end tangents
    /// (none on a line). A guess only, as [`FootBlend::long_piece`]: each piece is proved, or cut as
    /// before.
    ///
    /// # Errors
    ///
    /// Those of the joint's evaluation.
    fn long_cuts(
        &self,
        k: &Kernel,
        law: LegLaw,
        a: &FootStation,
        b: &FootStation,
    ) -> Result<Option<usize>> {
        let [z0, z1] = law.legs;
        let z = z0.min(z1);
        if law.ramp.is_some() || !(z.is_finite() && z > 0.0) {
            return Ok(None);
        }
        let (middle, turned) = self.root_at(k, 0.5 * (a.t + b.t))?;
        let before = a.root.distance(middle);
        let after = middle.distance(b.root);
        // (infinite on a line; `min` passes over a half of no length)
        let radius =
            (before / (turned - a.tangent).length()).min(after / (b.tangent - turned).length());
        let longest = (8.0 * radius * LONG_GAP * CHAIN_FIRST * z / ROOT_GAP).sqrt();
        let length = before + after;
        if longest <= PIECE_OF_LEG * z || length <= PIECE_OF_LEG * z {
            return Ok(None);
        }
        Ok(Some(
            (length / longest).ceil().clamp(1.0, MAX_PIECES) as usize
        ))
    }

    /// The stretch from `a` to `b` (side `i`'s stations) cut into pieces no longer than a
    /// share of the smaller leg ([`PIECE_OF_LEG`], [`FootBlend::side_work`]), each not yet
    /// halved, or into `long` of them, each marked to be cut so where it is not proved
    /// ([`LONG_PIECE`]); or the station of its own that is not made.
    ///
    /// # Errors
    ///
    /// Native invalid input for a leg that is not finite and positive; those of the
    /// evaluations.
    fn cut_stretch(
        &self,
        k: &Kernel,
        i: usize,
        law: LegLaw,
        a: FootStation,
        b: FootStation,
        long: Option<usize>,
    ) -> Result<std::result::Result<Vec<CutPiece>, SideMiss>> {
        // the smaller leg at a parameter: the weld's, or in a zone the law's there
        let least = |t: f64| law.at(t).iter().fold(f64::INFINITY, |m, leg| m.min(*leg));
        let reach = least(a.t).min(least(b.t)) * PIECE_OF_LEG;
        if !(reach.is_finite() && reach > 0.0) {
            return Err(SolidError::invalid_input(OP, "a leg that is not positive"));
        }
        let cuts = (a.root.distance(b.root) / reach).ceil().max(1.0) as usize;
        let count = long.unwrap_or(cuts).min(MAX_PIECES as usize);
        let depth = if long.is_some() { LONG_PIECE } else { 0 };
        let mut pieces = Vec::new();
        let mut from = a;
        for j in 1..=count {
            let to = if j == count {
                b
            } else {
                let t = a.t + (b.t - a.t) * j as f64 / count as f64;
                let Some(z) = law.leg(i, t) else {
                    return Err(defect(
                        "a side's proof was asked for a support that is not one of the blend's two",
                    ));
                };
                match self.side_station(k, i, t, z, Some(&from))? {
                    Ok(s) => s,
                    Err(kind) => return Ok(Err(SideMiss::Foot { t, kind })),
                }
            };
            pieces.push((from, to, depth));
            from = to;
        }
        Ok(Ok(pieces))
    }

    /// Proves support `i`'s feet over its pieces `work` ([`FootBlend::side_work`]) at its leg
    /// of `legs`: over each piece `T` of the leader, Krawczyk's test (`geom::krawczyk`) on the
    /// foot's equations `G₁ = (S − e(t))·e′(t)`, `G₂ = |S − e(t)|² − z²` with `t` ranging over
    /// all of `T`, in a box about the piece's two ends' feet on the support's NURBS form
    /// ([`FootBlend::prove_piece`]). A pass proves, for every `t` in `T`, one foot in the box
    /// and no other: the continuation of the ends' feet. Then the chain from the root to
    /// that foot ([`FootBlend::prove_chain`]): the foot is on the branch of the support's
    /// section that leaves the root along the face. A piece not proved is halved, at most
    /// [`PROOF_HALVINGS`] times, its middle a station of side `i`'s own. A support with no
    /// NURBS form is not proved on (no pieces).
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn prove_work(
        &self,
        k: &Kernel,
        i: usize,
        law: LegLaw,
        work: SideWork,
    ) -> Result<std::result::Result<SideProof, SideMiss>> {
        use crate::blend::fillet_section::certificate::NurbsCurve;
        let (Some(side), Some(_)) = (self.sides.get(i), law.legs.get(i)) else {
            return Err(defect(
                "a side's proof was asked for a support that is not one of the blend's two",
            ));
        };
        // each piece and its halves from the work list (no recursion): (start, end, depth)
        let (mut work, stations) = work;
        let mut proof = SideProof {
            stations,
            ..SideProof::default()
        };
        let Some(support) = ProofSupport::of(k, &side.surface)? else {
            return Ok(Ok(proof));
        };
        let leader = NurbsCurve::of(&self.leader)?;
        // the last foot on the form: the next piece's start, to place it near
        let mut guess: Option<Point2> = None;
        let (mut ahead, mut beside) = (ChainsAhead::default(), true);
        while let Some((a, b, depth)) = work.pop() {
            k.check_cancelled(OP)?;
            let (Some(&fa), Some(&fb)) = (a.feet.get(i), b.feet.get(i)) else {
                return Err(defect(
                    "a station lacked the foot of a support it is proved on, though every station is built with both",
                ));
            };
            if beside && ahead.is_empty() {
                let piece = (a, b, depth);
                match self.chains_ahead(k, &support, &leader, i, law, &piece, &work, guess)? {
                    Some(made) => ahead = made,
                    None => beside = false,
                }
            }
            // (a piece after a halving starts where its guess does not: place it afresh)
            if depth > 0 {
                guess = None;
            }
            // the leg over the piece: the weld's, or in a zone enclosed between its ends'
            let (Some(za), Some(zb)) = (law.leg(i, a.t), law.leg(i, b.t)) else {
                return Err(defect(
                    "a side's proof was asked for a support that is not one of the blend's two",
                ));
            };
            let z = Ivl::new(za.min(zb), za.max(zb));
            // (worked out ahead: taken with the work it counted and the guess it left)
            let proved = if let Some((feet, chain, left)) = ahead.pop_front() {
                guess = left;
                let (chained, counted) = chain;
                k.work_counters.add_counted(&feet);
                k.work_counters.add_counted(&counted);
                chained?
            } else {
                match Self::prove_piece(k, &support, &leader, a.t, b.t, z, fa, fb, &mut guess)? {
                    // the chain where the leg holds over the piece; in a shaped end's zone,
                    // where it changes, the feet alone are proved
                    Some((.., path)) if za == zb => self
                        .prove_chain(k, &support, &leader, i, &a, &b, za, path, None)?
                        .map(|_| path),
                    Some((.., path)) => Some(path),
                    None => None,
                }
            };
            if let Some(path) = proved {
                proof.pieces.push(SidePiece {
                    from: a.t.min(b.t),
                    to: a.t.max(b.t),
                    path,
                });
                continue;
            }
            // what was worked out past it was placed from a guess it no longer leaves
            ahead.clear();
            // a long piece not proved: its stretch cut as it would have been, each piece
            // proved and halved as before
            if depth == LONG_PIECE {
                match self.cut_stretch(k, i, law, a, b, None)? {
                    Ok(pieces) => work.extend(pieces.into_iter().rev()),
                    Err(miss) => return Ok(Err(miss)),
                }
                guess = None;
                continue;
            }
            if depth >= PROOF_HALVINGS {
                return Ok(Err(SideMiss::Unproved {
                    halvings: proof.halvings,
                    stations: proof.stations,
                    graze: self.graze(k, i, &a, &b)?,
                }));
            }
            let m = 0.5 * (a.t + b.t);
            let Some(zm) = law.leg(i, m) else {
                return Err(defect(
                    "a side's proof was asked for a support that is not one of the blend's two",
                ));
            };
            let mid = match self.side_station(k, i, m, zm, Some(&a))? {
                Ok(s) => s,
                Err(kind) => return Ok(Err(SideMiss::Foot { t: m, kind })),
            };
            proof.halvings += 1;
            proof.stations += 1;
            work.push((mid, b, depth + 1));
            work.push((a, mid, depth + 1));
        }
        Ok(Ok(proof))
    }

    /// The chains ([`FootBlend::prove_chain`]) of the piece `first` and of those next in the work
    /// list `work` (the last first), worked out on the kept workers
    /// ([`crate::beside::work_beside`]), up to a round of them. Their feet are proved here one after
    /// another, each placed as in its own turn (from the guess the one before leaves, or afresh); a
    /// piece whose feet are not proved, a halved one and one in a shaped end's zone end the round.
    /// So each answer is the one its turn would give, and the work it counted is added only when it
    /// is taken. Empty where too few pieces follow here; `None` where nothing is worked out beside
    /// in this call (no workers, or another call holds them), not to be asked again.
    ///
    /// # Errors
    ///
    /// A cancelled proof; any other is left to the piece's own turn.
    #[allow(clippy::too_many_arguments)]
    fn chains_ahead(
        &self,
        k: &Kernel,
        support: &ProofSupport,
        leader: &crate::blend::fillet_section::certificate::NurbsCurve,
        i: usize,
        law: LegLaw,
        first: &CutPiece,
        work: &[CutPiece],
        mut guess: Option<Point2>,
    ) -> Result<Option<ChainsAhead>> {
        let fresh = |piece: &&CutPiece| piece.2 == 0 || piece.2 == LONG_PIECE;
        let round = || {
            std::iter::once(first)
                .chain(work.iter().rev())
                .take(crate::beside::one_round())
                .take_while(fresh)
        };
        let Some(z) = law.leg(i, first.0.t).filter(|_| law.ramp.is_none()) else {
            return Ok(None);
        };
        if crate::beside::declines(k) {
            return Ok(None);
        }
        if round().count() < AHEAD_FROM {
            return Ok(Some(ChainsAhead::default()));
        }
        // (on a kernel of its own, as a worker's: its counts are each piece's)
        let own = k.metadata_view(&k.context);
        let mut pieces = Vec::new();
        for &(a, b, depth) in round() {
            // (a long piece is placed afresh, as in its own turn)
            if depth > 0 {
                guess = None;
            }
            let (Some(&fa), Some(&fb)) = (a.feet.get(i), b.feet.get(i)) else {
                break;
            };
            let leg = Ivl::from(z);
            let made = Self::prove_piece(&own, support, leader, a.t, b.t, leg, fa, fb, &mut guess);
            match made {
                Ok(Some((.., path))) => {
                    pieces.push((a, b, path, own.work_counters.take_counted(), guess));
                }
                Err(e) if e.is_cancelled() => return Err(e),
                Ok(None) | Err(_) => break,
            }
        }
        if pieces.len() < 2 {
            return Ok(Some(ChainsAhead::default()));
        }
        let made = crate::beside::work_beside(k, pieces.len(), |wk, j| match pieces.get(j) {
            Some((a, b, path, ..)) => self
                .prove_chain(wk, support, leader, i, a, b, z, *path, None)
                .map(|proved| proved.map(|_| *path)),
            None => Ok(None),
        });
        Ok(made.map(|made| {
            made.into_iter()
                .zip(pieces)
                .map(|(chain, (.., feet, left))| (feet, chain, left))
                .collect()
        }))
    }

    /// The leader's parameter of the end of the piece from `a` to `b` (side `i`'s stations)
    /// at which that side's foot equations are near singular, where one is: the leg's circle
    /// grazes the face's section there, and the two toes on it meet.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn graze(&self, k: &Kernel, i: usize, a: &FootStation, b: &FootStation) -> Result<Option<f64>> {
        let Some(side) = self.sides.get(i) else {
            return Ok(None);
        };
        for s in [a, b] {
            let (Some(&uv), Some(&foot)) = (s.uv.get(i), s.feet.get(i)) else {
                continue;
            };
            let d = side
                .surface
                .evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
            let (Some(&du), Some(&dv)) = (
                d.get(1).and_then(|r| r.first()),
                d.first().and_then(|r| r.get(1)),
            ) else {
                continue;
            };
            let w = foot - s.root;
            let (a11, a12) = (du.dot(s.tangent), dv.dot(s.tangent));
            let (a21, a22) = (2.0 * w.dot(du), 2.0 * w.dot(dv));
            let det = a11 * a22 - a12 * a21;
            let scale = det::hypot(a11, a21) * det::hypot(a12, a22);
            if det.abs() <= 1e-6 * scale {
                return Ok(Some(s.t));
            }
        }
        Ok(None)
    }

    /// Proves that the corner's rise keeps one sign over the segment `segment`: `(n₁ ×
    /// n₂)·e′` not 0 and of the same sign on every piece, `nᵢ` the supports' normals over the
    /// root's path ([`FootBlend::root_normal_over`]) and `e′` the leader's rate over the
    /// piece. So the corner stays an inside corner between the stations
    /// [`FootBlend::of_edge`] reads it at. It is the pair's, not a side's, and the joint's
    /// alone: its pieces are the stretches between the segment's
    /// [`FootBlend::proof_stations`], each halved where the sign is not decided (at most
    /// [`RISE_HALVINGS`] times), and no leg enters it. It is not part of a side's proof
    /// ([`FootBlend::prove_side`]), so it cannot move a leg's fit. Where a support has no
    /// NURBS form the rise is not proved.
    ///
    /// # Errors
    ///
    /// Native invalid input where the rise is proved of two signs (an outside or a tangent
    /// stretch of the edge); [`BlendFailure::NotCertified`], with no size, where its sign is
    /// not decided over a piece after the halvings; those of the evaluations.
    fn prove_rise(&self, k: &Kernel, segment: [f64; 2]) -> Result<()> {
        use crate::blend::fillet_section::certificate::{curve_derivs_over_about, NurbsCurve};
        let [one, two] = &self.sides;
        let (Some(first), Some(second)) = (
            ProofSupport::of(k, &one.surface)?,
            ProofSupport::of(k, &two.surface)?,
        ) else {
            return Ok(());
        };
        let leader = NurbsCurve::of(&self.leader)?;
        let [a, b] = segment;
        let ts = self.proof_stations(a, b)?;
        // each piece and its halves from a work list (no recursion): (start, end, depth)
        let mut work: Vec<(f64, f64, usize)> = ts
            .iter()
            .zip(ts.iter().skip(1))
            .map(|(&lo, &hi)| (lo, hi, 0))
            .collect();
        work.reverse();
        // the rise's sign (positive or not) on the pieces proved so far
        let mut rise: Option<bool> = None;
        let mut halvings = 0;
        while let Some((lo, hi, depth)) = work.pop() {
            k.check_cancelled(OP)?;
            let normals = (
                self.root_normal_over(k, &first, &leader, lo, hi)?,
                self.root_normal_over(k, &second, &leader, lo, hi)?,
            );
            let sign = if let (Some(n1), Some(n2)) = normals {
                // the rate alone, enclosed about the piece's joint point ([`joint_point`])
                let Some(about) = joint_point(&leader, 0.5 * (lo + hi))? else {
                    return Err(defect(
                        "the leader's point at a piece of its own interval is not finite",
                    ));
                };
                let over = curve_derivs_over_about(&leader, Ivl::new(lo, hi), 1, None, about)?;
                let Some(&d) = over.get(1) else {
                    return Err(defect(
                        "the leader's derivatives over a piece of its own interval came back without the first",
                    ));
                };
                let r = idot(icross(n1, n2), d);
                if r.lo > 0.0 {
                    Some(true)
                } else if r.hi < 0.0 {
                    Some(false)
                } else {
                    None
                }
            } else {
                None
            };
            match (sign, rise) {
                (Some(s), Some(was)) if s != was => {
                    return Err(SolidError::invalid_input(
                        OP,
                        "a weld bead lies in an inside corner (a concave edge) only, not on an outside or a tangent edge",
                    ));
                }
                (Some(s), _) => rise = Some(s),
                (None, _) if depth >= RISE_HALVINGS => {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::NotCertified {
                            halvings,
                            stations: ts.len(),
                        },
                    ));
                }
                (None, _) => {
                    let m = 0.5 * (lo + hi);
                    halvings += 1;
                    work.push((m, hi, depth + 1));
                    work.push((lo, m, depth + 1));
                }
            }
        }
        Ok(())
    }

    /// The normal `S_u × S_v` of `support`'s form (in the form's own sense), enclosed over
    /// the root's place on the form for every parameter of the leader's piece `lo..hi`: over
    /// the box [`FootBlend::root_box`] proves the root in. `None` where that box is not
    /// proved or the form's partials are not enclosed over it.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn root_normal_over(
        &self,
        k: &Kernel,
        support: &ProofSupport,
        leader: &crate::blend::fillet_section::certificate::NurbsCurve,
        lo: f64,
        hi: f64,
    ) -> Result<Option<crate::blend::fillet_section::series::V3<Ivl>>> {
        let (from, _) = self.root_at(k, lo)?;
        let (to, _) = self.root_at(k, hi)?;
        let Some(held) = Self::root_box(k, support, leader, [from, to], [lo, hi])? else {
            return Ok(None);
        };
        let Some(about) = joint_point(leader, 0.5 * (lo + hi))? else {
            return Ok(None);
        };
        Ok(support
            .partials_shifted(held, 1, Some(about))?
            .map(|p| icross(p.at(1, 0), p.at(0, 1))))
    }

    /// The box of `support`'s form that holds the root's place on it for every parameter of
    /// the leader's piece `piece`, proved: Krawczyk's test as [`FootBlend::prove_piece`] runs
    /// it for a foot, about the straight path between the two ends' roots (`ends`) placed on
    /// the form, `x(t) = x̃ + s (t − t̃) + δ`, on the equations `w·a = 0`, `w·b = 0` with
    /// `w = S(x(t)) − e(t)` in its centred form and `a`, `b` the form's two partials at the
    /// path's middle, held fixed. A pass proves, for every `t` of the piece, one point of the
    /// form in the box, and no other, at which `S − e(t)` is square to `a` and `b`: the root
    /// itself where the leader lies on the form, and its foot on the form where it lies off
    /// it by the edge's tolerance. The box is that path's plus the correction's: the line
    /// between the ends' roots alone does not hold a root that curves between them on the
    /// form. `None` where a root does not drop onto the form or the test does not pass.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    fn root_box(
        k: &Kernel,
        support: &ProofSupport,
        leader: &crate::blend::fillet_section::certificate::NurbsCurve,
        ends: [Point3; 2],
        piece: [f64; 2],
    ) -> Result<Option<[Ivl; 2]>> {
        use crate::blend::fillet_section::certificate::curve_derivs_over_about;
        use crate::blend::fillet_section::series::V3;
        use crate::geom::krawczyk::{inverse_of_columns2, krawczyk_region};
        let ([from, to], [lo, hi]) = (ends, piece);
        let Some(ua) = support.place(k, from, None)? else {
            return Ok(None);
        };
        let Some(ub) = support.place(k, to, Some(ua))? else {
            return Ok(None);
        };
        let ub = support.unwrapped(ub, ua);
        let span = hi - lo;
        if span == 0.0 {
            return Ok(None);
        }
        let tm = 0.5 * (lo + hi);
        let dt = Ivl::new(lo, hi) - Ivl::from(tm);
        let mid = [0.5 * (ua.x + ub.x), 0.5 * (ua.y + ub.y)];
        let slope = [(ub.x - ua.x) / span, (ub.y - ua.y) / span];
        // the joint and the support about the joint's point at t̃ ([`joint_point`])
        let Some(about) = joint_point(leader, tm)? else {
            return Ok(None);
        };
        let at_mid = curve_derivs_over_about(leader, Ivl::from(tm), 1, None, about)?;
        let over = curve_derivs_over_about(leader, Ivl::new(lo, hi), 1, None, about)?;
        let (Some(&em), Some(&rate_e)) = (at_mid.first(), over.get(1)) else {
            return Ok(None);
        };
        let [m0, m1] = mid.map(Ivl::from);
        let [s0, s1] = slope.map(Ivl::from);
        // the two fixed directions: the form's partials at the path's middle
        let Some(here) = support.partials_shifted([m0, m1], 1, Some(about))? else {
            return Ok(None);
        };
        let fixed = |v: V3<Ivl>| V3 {
            x: Ivl::from(v.x.mid()),
            y: Ivl::from(v.y.mid()),
            z: Ivl::from(v.z.mid()),
        };
        let (along_u, along_v) = (fixed(here.at(1, 0)), fixed(here.at(0, 1)));
        let scale = |v: V3<Ivl>, by: Ivl| V3 {
            x: v.x * by,
            y: v.y * by,
            z: v.z * by,
        };
        let add = |p: V3<Ivl>, q: V3<Ivl>| V3 {
            x: p.x + q.x,
            y: p.y + q.y,
            z: p.z + q.z,
        };
        // w at t̃ over the δ box; its rate w′ along the path and S's first partials, over the
        // box the path sweeps with δ
        let centred = |delta: [Ivl; 2]| -> Result<Option<[V3<Ivl>; 4]>> {
            let [d0, d1] = delta;
            let Some(at) = support.partials_shifted([m0 + d0, m1 + d1], 0, Some(about))? else {
                return Ok(None);
            };
            let swept = [m0 + d0 + s0 * dt, m1 + d1 + s1 * dt];
            let Some(p) = support.partials_shifted(swept, 1, Some(about))? else {
                return Ok(None);
            };
            let (su, sv) = (p.at(1, 0), p.at(0, 1));
            let rate = isub(add(scale(su, s0), scale(sv, s1)), rate_e);
            Ok(Some([isub(at.at(0, 0), em), rate, su, sv]))
        };
        // the equations centred along the path: w(t̃)·a + (w′·a) (t − t̃), and b's
        let value = |delta: [Ivl; 2]| -> Result<Option<[Ivl; 2]>> {
            Ok(centred(delta)?.map(|[wm, rate, ..]| {
                [
                    idot(wm, along_u) + idot(rate, along_u) * dt,
                    idot(wm, along_v) + idot(rate, along_v) * dt,
                ]
            }))
        };
        let jacobian = |delta: [Ivl; 2]| -> Result<Option<[[Ivl; 2]; 2]>> {
            // by columns: the partials in δ_u, then in δ_v
            Ok(centred(delta)?.map(|[_, _, su, sv]| {
                [
                    [idot(su, along_u), idot(su, along_v)],
                    [idot(sv, along_u), idot(sv, along_v)],
                ]
            }))
        };
        // the preconditioner: the Jacobian's middle inverted
        let Some(j) = jacobian([Ivl::from(0.0); 2])? else {
            return Ok(None);
        };
        let middle = j.map(|col| col.map(Ivl::mid));
        let Some(c) = inverse_of_columns2(&middle) else {
            return Ok(None);
        };
        let Some(([d0, d1], _)) = krawczyk_region::<2>([0.0; 2], c, &value, &jacobian)? else {
            return Ok(None);
        };
        Ok(Some([m0 + d0 + s0 * dt, m1 + d1 + s1 * dt]))
    }

    /// Krawczyk's test for one support's foot over a piece `[ta, tb]` of the leader, `fa` and
    /// `fb` the feet at its ends and `z` the leg (an interval where a leg law changes it over
    /// the piece: the test then holds for every leg in it). The foot is taken as the straight path
    /// between the ends' feet on the support's form plus a correction `δ`, `x(t) = x̃ + s (t −
    /// t̃) + δ` about the middle `t̃`, and `w(t) = S(x(t)) − e(t)` is enclosed in its centred
    /// form `w(t̃) + w′(X, T) (t − t̃)`, `w′ = S_u s_u + S_v s_v − e′`: the root and the toe move
    /// together, and the centred form keeps them together (enclosed apart, the toe's travel
    /// along the joint would enter the Jacobian at its full size). The unknowns are `δ`, about
    /// 0; the equations `G₁ = w·e′`, `G₂ = |w|² − z²` hold for every `t` in the piece.
    /// Proved, the box of the foot's parameters on the form over the whole piece (the path
    /// plus the correction's box) and `w` over it in its centred form (narrow: the root's
    /// and the toe's travel along the joint cancel in it); `None` where it is not proved.
    #[allow(clippy::too_many_arguments)]
    fn prove_piece(
        k: &Kernel,
        support: &ProofSupport,
        leader: &crate::blend::fillet_section::certificate::NurbsCurve,
        ta: f64,
        tb: f64,
        z: Ivl,
        fa: Point3,
        fb: Point3,
        guess: &mut Option<Point2>,
    ) -> Result<Option<ProvedPiece>> {
        crate::profile::profile_scope!(k, "weld::foot::prove_piece");
        use crate::blend::fillet_section::certificate::curve_derivs_over_about;
        use crate::blend::fillet_section::series::V3;
        // the feet on the form, the second placed near the first (one side of a seam)
        // (the piece before ended at this foot: its place is that piece's end)
        let ua = match *guess {
            Some(uv) => uv,
            None => match support.place(k, fa, None)? {
                Some(uv) => uv,
                None => return Ok(None),
            },
        };
        let Some(ub) = support.place(k, fb, Some(ua))? else {
            return Ok(None);
        };
        let unwrap = |x: f64, near: f64, p: Option<f64>| match p {
            Some(p) if p > 0.0 => x + p * ((near - x) / p).round(),
            _ => x,
        };
        let [pu, pv] = support.period;
        let ub = Point2::new(unwrap(ub.x, ua.x, pu), unwrap(ub.y, ua.y, pv));
        *guess = Some(ub);
        let (lo, hi) = (ta.min(tb), ta.max(tb));
        let tm = 0.5 * (lo + hi);
        let dt = Ivl::new(lo, hi) - Ivl::from(tm);
        let span = tb - ta;
        if span == 0.0 {
            return Ok(None);
        }
        let mid = [0.5 * (ua.x + ub.x), 0.5 * (ua.y + ub.y)];
        let slope = [(ub.x - ua.x) / span, (ub.y - ua.y) / span];
        let Some(about) = joint_point(leader, tm)? else {
            return Ok(None);
        };
        let at_mid = curve_derivs_over_about(leader, Ivl::from(tm), 1, None, about)?;
        let over = curve_derivs_over_about(leader, Ivl::new(lo, hi), 2, None, about)?;
        let (Some(&em), Some(&dm), Some(&d), Some(&dd)) =
            (at_mid.first(), at_mid.get(1), over.get(1), over.get(2))
        else {
            return Ok(None);
        };
        let scale = |v: V3<Ivl>, a: Ivl| V3 {
            x: v.x * a,
            y: v.y * a,
            z: v.z * a,
        };
        let add = |a: V3<Ivl>, b: V3<Ivl>| V3 {
            x: a.x + b.x,
            y: a.y + b.y,
            z: a.z + b.z,
        };
        let s = slope.map(Ivl::from);
        let [m0, m1] = mid.map(Ivl::from);
        // w over the δ box and the piece, centred at t̃; its rate w′ along the path; S's
        // first partials over the box x(T) + δ they are read on; and w at t̃
        let centred = |delta: [Ivl; 2]| -> Result<Option<Centred>> {
            let [d0, d1] = delta;
            let Some(here) = support.partials_shifted([m0 + d0, m1 + d1], 0, Some(about))? else {
                return Ok(None);
            };
            let [s0, s1] = s;
            let swept = [m0 + d0 + s0 * dt, m1 + d1 + s1 * dt];
            let Some(p) = support.partials_shifted(swept, 1, Some(about))? else {
                return Ok(None);
            };
            let (su, sv) = (p.at(1, 0), p.at(0, 1));
            let slope_w = isub(add(scale(su, s0), scale(sv, s1)), d);
            let wm = isub(here.at(0, 0), em);
            let w = add(wm, scale(slope_w, dt));
            Ok(Some((w, slope_w, su, sv, wm)))
        };
        let zz = z * z;
        let two = Ivl::from(2.0);
        // the equations centred along the path: G(t̃) + G′(T) (t − t̃), G′ their total rate
        // along it, (w′·e′ + w·e″, 2 w·w′), which nearly vanishes where the path follows the
        // foot (enclosed apart, w·e″ alone, the leg times the joint's turn, would not)
        let value = |delta: [Ivl; 2]| -> Result<Option<[Ivl; 2]>> {
            Ok(centred(delta)?.map(|(w, rate, _, _, wm)| {
                let g1 = idot(wm, dm) + (idot(rate, d) + idot(w, dd)) * dt;
                let g2 = idot(wm, wm) - zz + two * idot(w, rate) * dt;
                [g1, g2]
            }))
        };
        let jacobian = |delta: [Ivl; 2]| -> Result<Option<[[Ivl; 2]; 2]>> {
            // by columns: the partials in δ_u, then in δ_v
            Ok(centred(delta)?.map(|(w, _, su, sv, _)| {
                [
                    [idot(su, d), two * idot(w, su)],
                    [idot(sv, d), two * idot(w, sv)],
                ]
            }))
        };
        // proved: one foot in the box for every t, and the box holds the path's ends (the
        // stations' feet, δ = 0 there), so that foot is theirs
        let Some((delta, region)) = krawczyk_about([0.0; 2], &value, &jacobian)?
            .filter(|(b, _)| b.iter().all(|x| x.lo <= 0.0 && x.hi >= 0.0))
        else {
            return Ok(None);
        };
        let Some((w, ..)) = centred(delta)? else {
            return Ok(None);
        };
        let ([d0, d1], [s0, s1]) = (delta, s);
        Ok(Some((
            [m0 + d0 + s0 * dt, m1 + d1 + s1 * dt],
            w,
            PiecePath {
                mid,
                slope,
                region,
                held: delta,
            },
        )))
    }

    /// The chain from the root to support `i`'s foot over the piece from `a` to `b`, the foot
    /// proved about `foot` ([`FootBlend::prove_piece`]) at the leg `z`: for every `t` of the
    /// piece, the points of the support's section in the station's plane at each distance
    /// `ρ` from the root, `ρ` from near the root to `z`, are one branch, one point at each
    /// `ρ`, that leaves the root along the face (on the side `sides[i]` names) and ends in the
    /// foot. So the foot is the first point of that branch at the leg: the toe a leg gauge
    /// finds, not a point of the section that curves back, or of another sheet of it.
    ///
    /// The leg is climbed in steps from [`CHAIN_FIRST`] of it, each [`CHAIN_GROWTH`] times as
    /// far from the root as the one before, each a box ([`FootBlend::prove_box`]:
    /// Krawczyk's test with `t` over the piece and `ρ` over the step), the last about the
    /// foot's own path. A step whose test fails is halved in `ρ`, at most
    /// [`CHAIN_HALVINGS`] times, its middle a point proved as the steps' are (the first step
    /// toward the root, never to `start` or below); a chain proved without one takes the same
    /// steps as before. Below the first step, where the equations' two rows meet at the root
    /// (`|S − e|² = ρ²` loses its rank), the points are taken as `x = r(t) + ρ y` about the
    /// root's path `r(t)` on the form (the stations' roots on it, joined), and the test runs on
    /// `y` with the equations divided by `ρ` and `ρ²` (`W = (S(x) − e)/ρ`: `W·e′ = 0`,
    /// `|W|² = 1`), from `ρ` = [`ROOT_GAP`] times the bound on the gap `S(r(t)) − e(t)` (the
    /// root itself is known no closer). There `W` leaves along the face: `W·b > 0`, `b` the
    /// face's side times `n × e′`. Where two boxes meet, the branch's point at the piece's
    /// middle `t̃` is proved to rounding (a box of no extent in `t` and `ρ`) and lies strictly
    /// inside the regions of both, each of which holds one root only; the toe's lies so in the
    /// last box's and in the foot's own. Each box's root is continuous in `t` and `ρ` (its
    /// Jacobian is regular over its region), so the boxes' roots are one branch over all of
    /// the piece.
    ///
    /// `Some(n)` where it is proved, `n` the form's normal `S_u × S_v` over the root's path
    /// in its own sense (the first step reads it; the corner's rise encloses its own,
    /// [`FootBlend::prove_rise`]); `None` where any of it is not proved. With `cover`, each
    /// box's points of the branch are enclosed and added to it (the form over the box's
    /// region of the parameters, at the box's `t` and `ρ`), with how near the root the first
    /// reaches ([`StripCover`]).
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    #[allow(clippy::too_many_arguments)]
    fn prove_chain(
        &self,
        k: &Kernel,
        support: &ProofSupport,
        leader: &crate::blend::fillet_section::certificate::NurbsCurve,
        i: usize,
        a: &FootStation,
        b: &FootStation,
        z: f64,
        foot: PiecePath,
        mut cover: Option<&mut StripCover>,
    ) -> Result<Option<crate::blend::fillet_section::series::V3<Ivl>>> {
        crate::profile::profile_scope!(k, "weld::foot::prove_chain");
        use crate::blend::fillet_section::certificate::curve_derivs_over_about;
        use crate::blend::fillet_section::series::{v_add, v_scale, v_sub, V3};
        let Some(side) = self.sides.get(i) else {
            return Ok(None);
        };
        let span = b.t - a.t;
        if span == 0.0 || z <= 0.0 || !z.is_finite() {
            return Ok(None);
        }
        let (lo, hi) = (a.t.min(b.t), a.t.max(b.t));
        let tm = 0.5 * (lo + hi);
        let dt = Ivl::new(lo, hi) - Ivl::from(tm);
        // the roots on the form, on the foot's side of a seam
        let [fm0, fm1] = foot.mid;
        let near = Point2::new(fm0, fm1);
        let Some(ra) = support.place(k, a.root, Some(near))? else {
            return Ok(None);
        };
        let ra = support.unwrapped(ra, near);
        let Some(rb) = support.place(k, b.root, Some(ra))? else {
            return Ok(None);
        };
        let rb = support.unwrapped(rb, ra);
        let mr = [0.5 * (ra.x + rb.x), 0.5 * (ra.y + rb.y)];
        let [mr0, mr1] = mr;
        let sr = [(rb.x - ra.x) / span, (rb.y - ra.y) / span];
        // the joint and the support about the joint's point at t̃ ([`joint_point`]): the gap
        // and every test below read only differences and partials of order above 0
        let Some(about) = joint_point(leader, tm)? else {
            return Ok(None);
        };
        let at_mid = curve_derivs_over_about(leader, Ivl::from(tm), 1, None, about)?;
        let over = curve_derivs_over_about(leader, Ivl::new(lo, hi), 2, None, about)?;
        let (Some(&em), Some(&dm), Some(&d), Some(&dd)) =
            (at_mid.first(), at_mid.get(1), over.get(1), over.get(2))
        else {
            return Ok(None);
        };
        let [m0, m1] = mr.map(Ivl::from);
        let [s0, s1] = sr.map(Ivl::from);
        let path = [m0 + s0 * dt, m1 + s1 * dt];
        let (Some(pm), Some(pr)) = (
            support.partials_shifted([m0, m1], 1, Some(about))?,
            support.partials_shifted(path, 2, Some(about))?,
        ) else {
            return Ok(None);
        };
        // the gap S(r(t)) − e(t), to second order about t̃ (to first, the root's travel along
        // the joint would enter it at its full size)
        let two = Ivl::from(2.0);
        let g0 = v_sub(pm.at(0, 0), em);
        let g1 = v_sub(
            v_add(v_scale(pm.at(1, 0), s0), v_scale(pm.at(0, 1), s1)),
            dm,
        );
        let g2 = v_sub(
            v_add(
                v_add(
                    v_scale(pr.at(2, 0), s0 * s0),
                    v_scale(pr.at(1, 1), two * s0 * s1),
                ),
                v_scale(pr.at(0, 2), s1 * s1),
            ),
            dd,
        );
        let h = Ivl::from(dt.mag());
        let dt2 = Ivl::new(0.0, (h * h).hi);
        let gap = v_add(
            v_add(g0, v_scale(g1, dt)),
            v_scale(g2, Ivl::from(0.5) * dt2),
        );
        let mut steps: Vec<f64> = Vec::new();
        let mut up = z * CHAIN_FIRST;
        steps.push(up);
        while up < z {
            up = (up * CHAIN_GROWTH).min(z);
            steps.push(up);
        }
        let Some(&first) = steps.first() else {
            return Ok(None);
        };
        let start = (ROOT_GAP * ivl_norm(gap)).max(f64::MIN_POSITIVE);
        if !start.is_finite() || start >= first {
            return Ok(None);
        }
        // the branch's point at (t̃, ρ) (the station's foot there), on the form near `near`,
        // proved at its own (t̃, ρ) to rounding: where two boxes meet, this point in the regions
        // of both (each the only root there) makes their roots one; and the root on the support
        let (root, tangent) = self.root_at(k, tm)?;
        let point = |rho: f64, near: Point2| -> Result<Option<(Point2, [Ivl; 2], Point2)>> {
            let Ok((p, _, r)) = self.foot(k, i, root, tangent, rho, None)? else {
                return Ok(None);
            };
            let Some(u) = support.place(k, p, Some(near))? else {
                return Ok(None);
            };
            let at = support.unwrapped(u, near);
            let Some((kp, _)) = Self::prove_box(
                support,
                leader,
                [tm, tm],
                tm,
                [rho, rho],
                rho,
                [at.x, at.y],
                [0.0; 2],
                [0.0; 2],
            )?
            else {
                return Ok(None);
            };
            let [k0, k1] = kp;
            Ok(Some((at, [Ivl::from(at.x) + k0, Ivl::from(at.y) + k1], r)))
        };
        // each step's leg, the point its box is anchored at (the last at the foot's path's
        // middle) and its proved point
        let mut nodes: Vec<(f64, [f64; 2], [Ivl; 2])> = Vec::with_capacity(steps.len());
        let mut root_uv = None;
        let mut at = Point2::new(mr0, mr1);
        for &rho in &steps {
            let Some((p, held, r)) = point(rho, at)? else {
                return Ok(None);
            };
            root_uv = Some(r);
            at = p;
            nodes.push((rho, [p.x, p.y], held));
        }
        if let Some(last) = nodes.last_mut() {
            last.1 = foot.mid;
        }
        // the form's sense against the support's own normal, which the side was read against
        let Some(r) = root_uv else {
            return Ok(None);
        };
        let Some(ns) = normal_at(k, &side.surface, r)? else {
            return Ok(None);
        };
        let nf = ivl_mid(pm.at(1, 0)).0.cross(ivl_mid(pm.at(0, 1)).0);
        let agree = nf.dot(ns);
        if agree.is_nan() || agree.abs() <= 0.5 * nf.length() * ns.length() {
            return Ok(None);
        }
        let sense = side.side * agree.signum();
        let normal = icross(pr.at(1, 0), pr.at(0, 1));
        // below the first step, at `first`: y = (x − r(t))/ρ about the first point, W = gap/ρ +
        // S̄_x y (S̄_x the form's partials over the segment from r(t) to x, in r(T) + [0, ρ₁] Y)
        let [p0, p1] = path;
        let lift = |first: f64, y: [Ivl; 2]| -> Result<Option<[V3<Ivl>; 3]>> {
            let lifted_gap = v_scale(gap, Ivl::from(1.0) / Ivl::new(start, first));
            let reach = Ivl::new(0.0, first);
            let [y0, y1] = y;
            Ok(support
                .partials_shifted([p0 + reach * y0, p1 + reach * y1], 1, Some(about))?
                .map(|p| {
                    let (su, sv) = (p.at(1, 0), p.at(0, 1));
                    let w = v_add(lifted_gap, v_add(v_scale(su, y0), v_scale(sv, y1)));
                    [w, su, sv]
                }))
        };
        // a first step not proved is halved toward the root, at most CHAIN_HALVINGS times and
        // never to `start` or below; its upper half becomes a box of the climb
        let mut halvings = 0;
        let (ky, region, first) = loop {
            let Some(&(first, [x1u, x1v], _)) = nodes.first() else {
                return Ok(None);
            };
            let y_mid = [(x1u - mr0) / first, (x1v - mr1) / first];
            let value = |y: [Ivl; 2]| -> Result<Option<[Ivl; 2]>> {
                Ok(lift(first, y)?.map(|[w, ..]| [idot(w, d), idot(w, w) - Ivl::from(1.0)]))
            };
            let jacobian = |y: [Ivl; 2]| -> Result<Option<[[Ivl; 2]; 2]>> {
                Ok(lift(first, y)?.map(|[w, su, sv]| {
                    [
                        [idot(su, d), two * idot(w, su)],
                        [idot(sv, d), two * idot(w, sv)],
                    ]
                }))
            };
            if let Some((ky, region)) = krawczyk_about(y_mid, &value, &jacobian)? {
                break (ky, region, first);
            }
            let half = 0.5 * first;
            if halvings >= CHAIN_HALVINGS || start >= half {
                return Ok(None);
            }
            halvings += 1;
            let Some((p, held, _)) = point(half, Point2::new(mr0, mr1))? else {
                return Ok(None);
            };
            nodes.insert(0, (half, [p.x, p.y], held));
        };
        // it leaves along the face
        let Some([w, ..]) = lift(first, ky)? else {
            return Ok(None);
        };
        let into = idot(w, icross(normal, d)) * Ivl::from(sense);
        if into.lo <= 0.0 {
            return Ok(None);
        }
        // the strip's points below the first step, `x = r(t) + ρ y` with `ρ` from `start` to
        // the first step and `y` in Krawczyk's box: their enclosure; and those nearer the root
        // than `start`, in the ball of that radius about the joint's piece
        if let Some(c) = cover.as_deref_mut() {
            let reach = Ivl::new(0.0, first);
            let [ky0, ky1] = ky;
            let Some(q) = support.partials([p0 + reach * ky0, p1 + reach * ky1], 0)? else {
                return Ok(None);
            };
            c.boxes.push(([lo, hi], q.at(0, 0)));
            // nearer the root than `start`, the strip's points are within `start` of `e(t)`
            // (`over` is `e − about`: the cover holds the points themselves)
            let Some(&e) = over.first() else {
                return Ok(None);
            };
            let ball = Ivl::new(-start, start);
            let [ox, oy, oz] = about.map(Ivl::from);
            c.boxes.push((
                [lo, hi],
                V3 {
                    x: e.x + ox + ball,
                    y: e.y + oy + ball,
                    z: e.z + oz + ball,
                },
            ));
        }
        // the point at (t̃, ρ₁) in its region: y = (x − r(t̃))/ρ₁
        let inside = |e: Ivl, r: Ivl| e.lo > r.lo && e.hi < r.hi;
        let Some(&(_, _, [p0u, p0v])) = nodes.first() else {
            return Ok(None);
        };
        let [g0r, g1r] = region;
        let lift1 = Ivl::from(1.0) / Ivl::from(first);
        if !inside((p0u - m0) * lift1, g0r) || !inside((p0v - m1) * lift1, g1r) {
            return Ok(None);
        }
        // the climb, box by box: a box not proved is halved in ρ, at most CHAIN_HALVINGS times
        // (its own count), the middle a point proved as the steps' are
        let mut depth = vec![0_usize; nodes.len().saturating_sub(1)];
        let mut q = 0;
        while q + 1 < nodes.len() {
            let (Some(&(r0, [u0, v0], [a0, a1])), Some(&(r1, [u1, v1], [b0, b1])), Some(&halved)) =
                (nodes.get(q), nodes.get(q + 1), depth.get(q))
            else {
                return Ok(None);
            };
            let top = q + 2 == nodes.len();
            // along the joint, the root's slope moved toward the foot's with the leg; the last
            // step the foot's own
            let along = if top {
                foot.slope
            } else {
                let [fs0, fs1] = foot.slope;
                let [rs0, rs1] = sr;
                [rs0 + (fs0 - rs0) * r1 / z, rs1 + (fs1 - rs1) * r1 / z]
            };
            let out = [(u1 - u0) / (r1 - r0), (v1 - v0) / (r1 - r0)];
            let Some((kq, yq)) = Self::prove_box(
                support,
                leader,
                [lo, hi],
                tm,
                [r0, r1],
                r1,
                [u1, v1],
                along,
                out,
            )?
            else {
                if halved >= CHAIN_HALVINGS {
                    return Ok(None);
                }
                let rm = 0.5 * (r0 + r1);
                let Some((p, held, _)) = point(rm, Point2::new(u0, v0))? else {
                    return Ok(None);
                };
                nodes.insert(q + 1, (rm, [p.x, p.y], held));
                if let Some(h) = depth.get_mut(q) {
                    *h = halved + 1;
                }
                depth.insert(q + 1, halved + 1);
                continue;
            };
            // the strip's points over the step: `x = mid + along (t − t̃) + out (ρ − r1) + δ`,
            // `δ` in Krawczyk's box, and their enclosure
            if let Some(c) = cover.as_deref_mut() {
                let [o0, o1] = out;
                let [l0, l1] = along;
                let [d0, d1] = kq;
                let back = Ivl::new(r0, r1) - Ivl::from(r1);
                let x = [
                    Ivl::from(u1) + Ivl::from(l0) * dt + Ivl::from(o0) * back + d0,
                    Ivl::from(v1) + Ivl::from(l1) * dt + Ivl::from(o1) * back + d1,
                ];
                let Some(q) = support.partials(x, 0)? else {
                    return Ok(None);
                };
                c.boxes.push(([lo, hi], q.at(0, 0)));
            }
            // the points at (t̃, r0) and (t̃, r1) in this box's region there
            let [y0, y1] = yq;
            let [o0, o1] = out;
            let down = Ivl::from(r0) - Ivl::from(r1);
            if !inside(a0, Ivl::from(u1) + Ivl::from(o0) * down + y0)
                || !inside(a1, Ivl::from(v1) + Ivl::from(o1) * down + y1)
                || !inside(b0, Ivl::from(u1) + y0)
                || !inside(b1, Ivl::from(v1) + y1)
            {
                return Ok(None);
            }
            // and the toe at (t̃, z) in the foot's own region, about the same path
            if top {
                let [f0, f1] = foot.region;
                if !inside(b0, Ivl::from(u1) + f0) || !inside(b1, Ivl::from(v1) + f1) {
                    return Ok(None);
                }
            }
            q += 1;
        }
        Ok(Some(normal))
    }

    /// Krawczyk's test for a support's points at the distances `r` from the root over the
    /// piece `t` of the leader: the point of the support in the plane square to the leader
    /// through `e(t)` at the distance `ρ` from it, for every `t` in `t` and `ρ` in `r`, about
    /// the path `x(t, ρ) = mid + along (t − tm) + out (ρ − rm) + δ` on the form
    /// ([`FootBlend::prove_piece`]'s test with the distance a range too, its equations
    /// centred in both: `G₁ = w·e′`, `G₂ = |w|² − ρ²`, their rates in `ρ` `w_ρ·e′` and
    /// `2 w·w_ρ − 2ρ`, `w_ρ = S_u out_u + S_v out_v`). Proved, Krawczyk's box of `δ` (one point
    /// in it for every `t` and `ρ`) and the box the test ran on (that point the only one in
    /// it); `None` where it is not proved.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the enclosures.
    #[allow(clippy::too_many_arguments)]
    fn prove_box(
        support: &ProofSupport,
        leader: &crate::blend::fillet_section::certificate::NurbsCurve,
        t: [f64; 2],
        tm: f64,
        r: [f64; 2],
        rm: f64,
        mid: [f64; 2],
        along: [f64; 2],
        out: [f64; 2],
    ) -> Result<Option<([Ivl; 2], [Ivl; 2])>> {
        use crate::blend::fillet_section::certificate::curve_derivs_over_about;
        use crate::blend::fillet_section::series::{v_add, v_scale, V3};
        let [lo, hi] = t;
        let [r0, r1] = r;
        let dt = Ivl::new(lo, hi) - Ivl::from(tm);
        let rho = Ivl::new(r0, r1);
        let dr = rho - Ivl::from(rm);
        // the joint and the support about the joint's point at t̃ ([`joint_point`])
        let Some(about) = joint_point(leader, tm)? else {
            return Ok(None);
        };
        let at_mid = curve_derivs_over_about(leader, Ivl::from(tm), 1, None, about)?;
        let over = curve_derivs_over_about(leader, Ivl::new(lo, hi), 2, None, about)?;
        let (Some(&em), Some(&dm), Some(&d), Some(&dd)) =
            (at_mid.first(), at_mid.get(1), over.get(1), over.get(2))
        else {
            return Ok(None);
        };
        let [m0, m1] = mid.map(Ivl::from);
        let [s0, s1] = along.map(Ivl::from);
        let [q0, q1] = out.map(Ivl::from);
        let two = Ivl::from(2.0);
        // w over the δ box, the piece and the step, centred at (t̃, rm); its rates along the
        // joint and out along the leg; S's first partials over the swept box; w at (t̃, rm)
        let centred = |delta: [Ivl; 2]| -> Result<Option<[V3<Ivl>; 6]>> {
            let [d0, d1] = delta;
            let Some(here) = support.partials_shifted([m0 + d0, m1 + d1], 0, Some(about))? else {
                return Ok(None);
            };
            let swept = [m0 + d0 + s0 * dt + q0 * dr, m1 + d1 + s1 * dt + q1 * dr];
            let Some(p) = support.partials_shifted(swept, 1, Some(about))? else {
                return Ok(None);
            };
            let (su, sv) = (p.at(1, 0), p.at(0, 1));
            let rate = isub(v_add(v_scale(su, s0), v_scale(sv, s1)), d);
            let outward = v_add(v_scale(su, q0), v_scale(sv, q1));
            let wm = isub(here.at(0, 0), em);
            let w = v_add(v_add(wm, v_scale(rate, dt)), v_scale(outward, dr));
            Ok(Some([w, rate, outward, su, sv, wm]))
        };
        let rr = Ivl::from(rm) * Ivl::from(rm);
        let value = |delta: [Ivl; 2]| -> Result<Option<[Ivl; 2]>> {
            Ok(centred(delta)?.map(|[w, rate, outward, _, _, wm]| {
                let g1 = idot(wm, dm) + (idot(rate, d) + idot(w, dd)) * dt + idot(outward, d) * dr;
                let g2 = idot(wm, wm) - rr
                    + two * idot(w, rate) * dt
                    + (two * idot(w, outward) - two * rho) * dr;
                [g1, g2]
            }))
        };
        let jacobian = |delta: [Ivl; 2]| -> Result<Option<[[Ivl; 2]; 2]>> {
            Ok(centred(delta)?.map(|[w, _, _, su, sv, _]| {
                [
                    [idot(su, d), two * idot(w, su)],
                    [idot(sv, d), two * idot(w, sv)],
                ]
            }))
        };
        krawczyk_about([0.0; 2], &value, &jacobian)
    }
}

/// The highest power of the leader's parameter [`FootBlend::feet_series`] encloses: the cubic
/// Hermite remainder of a section's rows over a piece takes their fourth derivative.
pub const FEET_SERIES_ORDER: usize = 4;

/// A foot's Taylor coefficients in the leader's parameter, `a_k = a⁽ᵏ⁾ / k!` for
/// `k <= FEET_SERIES_ORDER`, each enclosed over a piece.
pub type FootSeries = [crate::blend::fillet_section::series::V3<Ivl>; FEET_SERIES_ORDER + 1];

/// What [`FootBlend::feet_series`] makes of one piece of its span.
enum PieceSeries {
    /// Both feet's series.
    Made(Box<[FootSeries; 2]>),
    /// A foot not proved, or its series not enclosed.
    NotEnclosed,
    /// A foot's box across a knot line of a support that is not analytic.
    CrossesKnot,
}

/// The series one span of a net is certified from ([`FootBlend::span_series`]): over all of it,
/// and over a sliver at its start and at its end; `None` where they are not enclosed.
type SpanSeries = Option<[[FootSeries; 2]; 3]>;

/// The series of the spans between stations, worked out a round of spans at a time beside each
/// other ([`crate::beside::work_beside`]) and taken in order.
#[derive(Default)]
struct SpansAhead(std::collections::VecDeque<(Result<SpanSeries>, Counted)>);

/// What [`FootBlend::feet_series`] reads of a joint whatever the span: the leader, and each
/// support's form with whether it is analytic; `None` for a support with no form.
struct SeriesForms<'a> {
    leader: crate::blend::fillet_section::certificate::NurbsCurve,
    supports: Option<[(&'a ProofSupport, bool); 2]>,
}

impl FootBlend {
    /// The [`SeriesForms`] of the joint, from its supports' forms ([`FootBlend::proof_forms`]).
    ///
    /// # Errors
    ///
    /// Those of the leader's form.
    fn series_forms<'a>(&self, forms: &'a [Option<ProofSupport>; 2]) -> Result<SeriesForms<'a>> {
        use crate::surface::surface::p2::SurfaceKind;
        let [one, two] = &self.sides;
        let analytic = |side: &FootSide| {
            matches!(
                side.surface.kind(),
                SurfaceKind::Plane(_)
                    | SurfaceKind::Cone(_)
                    | SurfaceKind::Sphere(_)
                    | SurfaceKind::Torus(_)
            )
        };
        Ok(SeriesForms {
            leader: crate::blend::fillet_section::certificate::NurbsCurve::of(&self.leader)?,
            supports: match forms {
                [Some(first), Some(second)] => {
                    Some([(first, analytic(one)), (second, analytic(two))])
                }
                _ => None,
            },
        })
    }

    /// The [`SpanSeries`] from the station at `ta` to the one at `tb`.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::feet_series`].
    fn span_series(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        ta: f64,
        tb: f64,
        read: &SeriesForms<'_>,
    ) -> Result<SpanSeries> {
        let sliver = RATE_PIECE * (tb - ta);
        let mut made = Vec::new();
        for (lo, hi) in [(ta, tb), (ta, ta + sliver), (tb - sliver, tb)] {
            match self.feet_series_of(k, legs, lo, hi, read)? {
                Some(series) => made.push(series),
                None => return Ok(None),
            }
        }
        Ok(<[[FootSeries; 2]; 3]>::try_from(made).ok())
    }

    /// The [`SpanSeries`] from the `j`-th of the stations `solved` to the next, asked in order:
    /// from `ahead`, which takes a round of the spans left when it has run out and there are enough
    /// of them, else worked out here (a span's own pieces then beside each other).
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::feet_series`].
    fn next_span(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        solved: &[FootStation],
        j: usize,
        read: &SeriesForms<'_>,
        ahead: &mut SpansAhead,
    ) -> Result<SpanSeries> {
        let of = |k: &Kernel, j: usize| match (solved.get(j), solved.get(j + 1)) {
            (Some(a), Some(b)) => self.span_series(k, legs, a.t, b.t, read),
            _ => Ok(None),
        };
        let left = solved.len().saturating_sub(j + 1);
        if ahead.0.is_empty() && left >= AHEAD_FROM {
            let round = left.min(crate::beside::one_round());
            let made = crate::beside::work_beside(k, round, |wk, x| of(wk, j + x));
            ahead.0.extend(made.unwrap_or_default());
        }
        match ahead.0.pop_front() {
            Some((made, counted)) => {
                k.work_counters.add_counted(&counted);
                made
            }
            None => of(k, j),
        }
    }

    /// Each foot's Taylor coefficients in the leader's parameter `t` ([`FootSeries`]) for
    /// every `t` in `[ta, tb]`, with the legs `legs`: the span cut into pieces as
    /// [`FootBlend::prove_side`] cuts it (no longer than a share of the smaller leg, a piece
    /// not proved halved; a line between two planes is first tried whole), each piece's feet
    /// proved, then the coefficients of the foot's
    /// parameters solved order by order from the foot's equations as series (`G₁ = w·e′`,
    /// `G₂ = |w|² − z²`, `w = S(x(t)) − e(t)`), each in intervals over the piece's box, the
    /// foot's point composed from them, and the pieces' enclosures hulled. `None` where a
    /// piece stays unproved, the span runs across a knot of the leader, a foot's box across
    /// a knot line of a support that is not analytic (its form is only as smooth as its knots
    /// allow there), or the equations' linear part is not proved invertible over a box. Feet
    /// on a support with no NURBS form are not enclosed (`None` too).
    ///
    /// # Errors
    ///
    /// Native invalid input for a leg that is not finite and positive; those of the
    /// evaluations and the enclosures.
    pub fn feet_series(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        ta: f64,
        tb: f64,
    ) -> Result<Option<[FootSeries; 2]>> {
        let forms = self.proof_forms(k)?;
        self.feet_series_of(k, legs, ta, tb, &self.series_forms(&forms)?)
    }

    /// [`FootBlend::feet_series`] with the joint's forms read already.
    ///
    /// # Errors
    ///
    /// Those of [`FootBlend::feet_series`].
    fn feet_series_of(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        ta: f64,
        tb: f64,
        read: &SeriesForms<'_>,
    ) -> Result<Option<[FootSeries; 2]>> {
        crate::profile::profile_scope!(k, "weld::foot::feet_series");
        use crate::blend::fillet_section::series::v_hull;
        check_legs(legs)?;
        let (lo, hi) = (ta.min(tb), ta.max(tb));
        if hi - lo <= 0.0
            || !(hi - lo).is_finite()
            || self.breaks()?.iter().any(|&x| lo < x && x < hi)
        {
            return Ok(None);
        }
        let (leader, Some(supports)) = (&read.leader, &read.supports) else {
            return Ok(None);
        };
        let Ok(first) = self.try_station(k, lo, legs, None)? else {
            return Ok(None);
        };
        let Ok(last) = self.try_station(k, hi, legs, Some(&first))? else {
            return Ok(None);
        };
        // the whole span as one piece where both supports are planes and the leader a line, as
        // prove_side's work tries it ([`LONG_PIECE`]), else cut. A line only: a straight spline
        // at an uneven pace is proved whole too, but its series, enclosed over every pace of the
        // span at once, comes out wide
        let law = LegLaw::whole(legs);
        let line = self.leader.degree()? == 1 && !self.leader.is_rational()?;
        let mut work = if line && (0..2).all(|i| self.long_piece(i, law, &first, &last)) {
            vec![(first, last, LONG_PIECE)]
        } else {
            match self.cut_span(k, legs, first, last)? {
                Some(pieces) => pieces,
                None => return Ok(None),
            }
        };
        // one piece's two series: none where one is not made, and whether its foot's box crosses a
        // knot line of a support that is not analytic
        let of_piece = |k: &Kernel, a: &FootStation, b: &FootStation| -> Result<PieceSeries> {
            let mut made: Vec<FootSeries> = Vec::new();
            for (i, &(support, analytic)) in supports.iter().enumerate() {
                let (Some(&z), Some(&fa), Some(&fb)) = (legs.get(i), a.feet.get(i), b.feet.get(i))
                else {
                    return Err(defect(
                        "a station lacked the foot of a support it is solved on, though every station is built with both",
                    ));
                };
                let proved = Self::prove_piece(
                    k,
                    support,
                    leader,
                    a.t,
                    b.t,
                    Ivl::from(z),
                    fa,
                    fb,
                    &mut None,
                )?;
                let crosses =
                    |iv: Ivl, knots: &[f64]| knots.iter().any(|&u| iv.lo < u && u < iv.hi);
                let series = match proved {
                    Some(([xu, xv], ..))
                        if !analytic
                            && (crosses(xu, &support.cn.u) || crosses(xv, &support.cn.v)) =>
                    {
                        return Ok(PieceSeries::CrossesKnot);
                    }
                    Some((x, w0, _)) => {
                        crate::profile::profile_scope!(k, "weld::foot::foot_series_over");
                        foot_series_over(support, leader, Ivl::new(a.t, b.t), x, w0)?
                    }
                    None => None,
                };
                match series {
                    Some(s) => made.push(s),
                    None => return Ok(PieceSeries::NotEnclosed),
                }
            }
            match made.as_slice() {
                [s1, s2] => Ok(PieceSeries::Made(Box::new([*s1, *s2]))),
                _ => Ok(PieceSeries::NotEnclosed),
            }
        };
        // the pieces as first cut, worked out beside each other; each taken in its turn
        let mut ahead = if work.len() >= AHEAD_FROM {
            crate::beside::work_beside(k, work.len(), |wk, j| match work.get(j) {
                Some((a, b, _)) => of_piece(wk, a, b),
                None => Ok(PieceSeries::NotEnclosed),
            })
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut hull: [Option<FootSeries>; 2] = [None, None];
        while let Some((a, b, depth)) = work.pop() {
            // (the pieces a halving puts on the list stand past those worked out)
            let made = if ahead.len() == work.len() + 1 {
                match ahead.pop() {
                    Some((made, counted)) => {
                        k.work_counters.add_counted(&counted);
                        made?
                    }
                    None => of_piece(k, &a, &b)?,
                }
            } else {
                of_piece(k, &a, &b)?
            };
            if let PieceSeries::CrossesKnot = made {
                return Ok(None);
            }
            if let PieceSeries::Made(series) = made {
                for (h, s) in hull.iter_mut().zip(*series) {
                    *h = Some(match h.take() {
                        None => s,
                        Some(old) => {
                            let mut out = old;
                            for (o, n) in out.iter_mut().zip(s) {
                                *o = v_hull(*o, n);
                            }
                            out
                        }
                    });
                }
                continue;
            }
            // a long piece not proved, or its series not enclosed: cut as it would have been
            if depth == LONG_PIECE {
                let Some(pieces) = self.cut_span(k, legs, a, b)? else {
                    return Ok(None);
                };
                work.extend(pieces);
                continue;
            }
            if depth >= PROOF_HALVINGS {
                return Ok(None);
            }
            let Ok(mid) = self.try_station(k, 0.5 * (a.t + b.t), legs, Some(&a))? else {
                return Ok(None);
            };
            work.push((mid, b, depth + 1));
            work.push((a, mid, depth + 1));
        }
        Ok(match hull {
            [Some(f1), Some(f2)] => Some([f1, f2]),
            _ => None,
        })
    }
}

impl FootBlend {
    /// The span from `first` to `last` cut into the pieces [`FootBlend::feet_series`] works
    /// through, as [`FootBlend::prove_side`] cuts a stretch (no longer than a share of the
    /// smaller leg), each not yet halved, the last piece first; `None` where a station between
    /// them is not made.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    fn cut_span(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        first: FootStation,
        last: FootStation,
    ) -> Result<Option<Vec<CutPiece>>> {
        crate::profile::profile_scope!(k, "weld::foot::cut_span");
        let reach = legs.iter().fold(f64::INFINITY, |m, z| m.min(*z)) * PIECE_OF_LEG;
        let count = (first.root.distance(last.root) / reach)
            .ceil()
            .clamp(1.0, MAX_PIECES) as usize;
        let mut pieces = Vec::new();
        let mut from = first;
        for j in 1..=count {
            let to = if j == count {
                last
            } else {
                let t = first.t + (last.t - first.t) * j as f64 / count as f64;
                let Ok(s) = self.try_station(k, t, legs, Some(&from))? else {
                    return Ok(None);
                };
                s
            };
            pieces.push((from, to, 0));
            from = to;
        }
        pieces.reverse();
        Ok(Some(pieces))
    }
}

/// The share of a span [`FootBlend::chord_net`] reads each end's rate over (one-sided: a
/// station on a knot of the leader ends two spans whose rates differ).
const RATE_PIECE: f64 = 1e-6;

/// The rounding [`FootBlend::chord_net`] adds to its bound, relative to `1 +` the net's
/// largest coordinate: the control points' few operations and the net's evaluation, far
/// below it (definitions-and-certificates.md §4.4's floors are about `1e-10` at part scale).
const NET_ROUNDING: f64 = 1e-10;

/// `|v|` over an enclosure: the root of the sum of its components' largest squares.
fn ivl_norm(v: crate::blend::fillet_section::series::V3<Ivl>) -> f64 {
    let m = [v.x.mag(), v.y.mag(), v.z.mag()];
    (m.iter().map(|c| c * c).sum::<f64>()).sqrt() * (1.0 + 4.0 * f64::EPSILON)
}

/// The middle of an enclosure, and its largest distance from it.
fn ivl_mid(v: crate::blend::fillet_section::series::V3<Ivl>) -> (Vec3, f64) {
    let mid = Vec3::new(v.x.mid(), v.y.mid(), v.z.mid());
    let r = [v.x, v.y, v.z]
        .iter()
        .zip([mid.x, mid.y, mid.z])
        .map(|(c, m)| (c.hi - m).max(m - c.lo))
        .map(|d| d * d)
        .sum::<f64>()
        .sqrt();
    (mid, r * (1.0 + 4.0 * f64::EPSILON))
}

/// The distance of `p` from an enclosure: 0 inside it.
fn ivl_gap(v: crate::blend::fillet_section::series::V3<Ivl>, p: Point3) -> f64 {
    [(v.x, p.x), (v.y, p.y), (v.z, p.z)]
        .iter()
        .map(|(c, x)| (c.lo - x).max(x - c.hi).max(0.0))
        .map(|d| d * d)
        .sum::<f64>()
        .sqrt()
}

/// The largest distance of a point from `p` in an enclosure.
fn ivl_off(v: crate::blend::fillet_section::series::V3<Ivl>, p: Point3) -> f64 {
    [(v.x, p.x), (v.y, p.y), (v.z, p.z)]
        .iter()
        .map(|(c, x)| (c.hi - x).abs().max((x - c.lo).abs()))
        .map(|d| d * d)
        .sum::<f64>()
        .sqrt()
        * (1.0 + 4.0 * f64::EPSILON)
}

/// What [`FootBlend::chord_net`] made: the net, its sides and its bound; or the bound of the
/// first span past the tolerance (the net is not made); or nothing, a span's series not
/// enclosed.
#[allow(clippy::large_enum_variant)] // one made per round of stations, never stored
enum Chord {
    Net(BSplineSurface, [BSplineCurve; 2], f64),
    Over(f64),
    NotEnclosed,
}

impl FootBlend {
    /// The chord's section face certified over the stations `solved` (in order along the
    /// leader, legs `legs`): on each span `[t_i, t_(i+1)]`, length `h`, each side of the net is
    /// the cubic Hermite through the stations' feet with each end's rate, the middle of its
    /// foot's first coefficient over a sliver of the span at that end
    /// ([`FootBlend::feet_series`] over [`RATE_PIECE`] of it); the net is linear across between
    /// its sides, as the chord is between its feet, so it is within the larger side's bound of
    /// the true section. A side's bound on the span is the Hermite remainder `h⁴/384 · max
    /// |a⁗| = h⁴/16 · max |a_4|` (the foot's series over the span) plus the net's distance from
    /// the Hermite of the true feet and rates (at each end the foot's distance from its series'
    /// enclosure plus `h/3` times the rate's distance from its own: the control points move by
    /// those, and the Bernstein basis sums to 1) plus [`NET_ROUNDING`]. The stations sit at
    /// the leader's knots, so no span runs across one. The net (u the leader's parameter,
    /// cubic, each station a knot of multiplicity 3: C1 within a span of the leader, C0 at
    /// its knots; v from foot 1 to foot 2, linear), its two sides, and the bound: the largest
    /// of the spans' ([`Chord::Net`]); the first span's bound past `tol` ([`Chord::Over`]: the
    /// rest are not enclosed); [`Chord::NotEnclosed`] where a span's series are not.
    ///
    /// # Errors
    ///
    /// Those of the series and of the net's construction.
    fn chord_net(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        solved: &[FootStation],
        tol: f64,
        read: &SeriesForms<'_>,
    ) -> Result<Chord> {
        crate::profile::profile_scope!(k, "weld::foot::chord_net");
        use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
        use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
        let mut sides: [Vec<Point3>; 2] = [Vec::new(), Vec::new()];
        let mut knots = Vec::new();
        let mut mults = Vec::new();
        let mut bound = 0.0_f64;
        let mut size = 0.0_f64;
        let mut ahead = SpansAhead::default();
        for (j, pair) in solved.windows(2).enumerate() {
            let &[a, b] = pair else { continue };
            let h = b.t - a.t;
            let Some([whole, start, end]) = self.next_span(k, legs, solved, j, read, &mut ahead)?
            else {
                return Ok(Chord::NotEnclosed);
            };
            if knots.is_empty() {
                knots.push(a.t);
                mults.push(4);
            } else if let Some(m) = mults.last_mut() {
                *m = 3;
            }
            knots.push(b.t);
            mults.push(4);
            for (i, side) in sides.iter_mut().enumerate() {
                let (Some(w), Some(s0), Some(s1), Some(&fa), Some(&fb)) = (
                    whole.get(i),
                    start.get(i),
                    end.get(i),
                    a.feet.get(i),
                    b.feet.get(i),
                ) else {
                    return Err(defect(
                        "a station or a series lacked the foot of a support, though both are made for the two",
                    ));
                };
                let (Some(&a4), Some(&p0), Some(&r0), Some(&p1), Some(&r1)) =
                    (w.get(4), s0.first(), s0.get(1), s1.first(), s1.get(1))
                else {
                    return Err(defect("a foot's series lacked an order it is made to"));
                };
                let (rate_a, da) = ivl_mid(r0);
                let (rate_b, db) = ivl_mid(r1);
                let ends = (ivl_off(p0, fa) + h / 3.0 * da).max(ivl_off(p1, fb) + h / 3.0 * db);
                let hermite = det::powi(h, 4) / 16.0 * ivl_norm(a4);
                bound = bound.max(hermite + ends);
                if bound > tol {
                    return Ok(Chord::Over(bound));
                }
                if side.is_empty() {
                    side.push(fa);
                }
                side.push(fa + rate_a * (h / 3.0));
                side.push(fb - rate_b * (h / 3.0));
                side.push(fb);
                size = size.max(fa.max_dimension()).max(fb.max_dimension());
            }
        }
        let [s1, s2] = &sides;
        if s1.len() < 4 || s1.len() != s2.len() {
            return Ok(Chord::NotEnclosed);
        }
        let bound = bound + NET_ROUNDING * (1.0 + size);
        let curve = |points: &[Point3]| {
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 3,
                control_points: points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &mults,
                knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
        };
        let mut points = Vec::new();
        for (p, q) in s1.iter().zip(s2) {
            points.push(*p);
            points.push(*q);
        }
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &mults,
            v_multiplicities: &[2, 2],
            u_knots: &knots,
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })?;
        Ok(Chord::Net(net, [curve(s1)?, curve(s2)?], bound))
    }
}

/// One row of a section, as series in the leader's parameter about a point `c₀`: its point
/// less `c₀`, times its weight, and its weight.
type RowSeries = (
    crate::blend::fillet_section::series::VSer<Ivl>,
    crate::blend::fillet_section::series::Ser<Ivl>,
);

/// The arc's five rows (`BeadArc::rows`: foot, corner, apex, corner, foot, weights `[1, w, 1,
/// w, 1]`) as series over a piece, from the feet's series `feet` and the leader's
/// derivatives `d` over it (at least to order `FEET_SERIES_ORDER + 1`), about `about`, for
/// the sagitta `sagitta` on the side `side` (`±1`: the sign of `(e′ × c)·(m − e)` there). In
/// their algebraic form, which is `BeadArc`'s: with `c = b − a` and `L = |c|`, the apex is
/// `m + side · h (e′ × c) / |e′ × c|` (`m` the chord's middle), the corners are the apex
/// `∓ c (1/4 + h²/L²)` (where the arc's tangents at its ends meet the one at its apex, at
/// `R tan(φ)` from it, `tan φ = 2|h|/L`), and `w = cos φ = 1/√(1 + 4h²/L²)`. `None` where `L`
/// or `|e′ × c|` is not proved positive.
///
/// Two halves ([`BeadFace::Halves`]): the rows `[a, corner₁, m, corner₂, b]` of
/// [`half_rows`], each half one piece from its end `p` to its end `q` over the half-chord
/// `L/2` at its sagitta `h`. With `r = 16h²/L²` (`tan²` of a quarter of the half's turn), the
/// piece's corner stands off its half-chord's middle `(p + q)/2` by `2h/(1 − r)` towards the
/// apex side (`(L/4) tan` of half its turn) and its weight is `w = (1 − r)/(1 + r)` (the cosine
/// of half its turn): in homogeneous form the corner times its weight is `(p + q)/2 · w +
/// side · 2h/(1 + r) (e′ × c)/|e′ × c|`, with no division by `1 − r`. A half at 0 is its
/// half-chord's middle, of weight 1.
///
/// [`half_rows`]: crate::surface::procedural_blend::bead::half_rows
///
/// # Errors
///
/// Those of the series.
fn arc_rows_series(
    feet: &[FootSeries; 2],
    d: &[crate::blend::fillet_section::series::V3<Ivl>],
    side: f64,
    face: BeadFace,
    about: Point3,
) -> Result<Option<[RowSeries; 5]>> {
    use crate::blend::fillet_section::series::{Ser, Trunc, VSer, V3};
    const N: usize = FEET_SERIES_ORDER;
    let tr = Trunc::new(N, 0)?;
    let zero = V3 {
        x: Ivl::from(0.0),
        y: Ivl::from(0.0),
        z: Ivl::from(0.0),
    };
    let one = || Ser::constant(Ivl::from(1.0));
    let of = |f: &FootSeries| {
        let mut v = VSer::constant(zero);
        for (kk, c) in f.iter().enumerate() {
            let at = if kk == 0 {
                [
                    c.x - Ivl::from(about.x),
                    c.y - Ivl::from(about.y),
                    c.z - Ivl::from(about.z),
                ]
            } else {
                [c.x, c.y, c.z]
            };
            for (comp, x) in v.a.iter_mut().zip(at) {
                comp.set(kk, 0, x);
            }
        }
        v
    };
    let [fa, fb] = feet;
    let (a, b) = (of(fa), of(fb));
    // the leader's rate: e′_k = D_(k+1) / k!
    let mut de = VSer::constant(zero);
    let mut fact = 1.0_f64;
    for kk in 0..=N {
        if kk > 0 {
            fact *= kk as f64;
        }
        let Some(dk) = d.get(kk + 1) else {
            return Ok(None);
        };
        let f = Ivl::from(1.0) / Ivl::from(fact);
        for (comp, x) in de.a.iter_mut().zip([dk.x, dk.y, dk.z]) {
            comp.set(kk, 0, x * f);
        }
    }
    let c = b.sub(&a, tr);
    let l2 = c.dot(&c, tr);
    let u = de.cross(&c, tr);
    let uu = u.dot(&u, tr);
    if !(l2.at(0, 0).is_positive() && uu.at(0, 0).is_positive()) {
        return Ok(None);
    }
    let inv_l = l2.inv_sqrt(tr)?;
    let toward = u.times(&uu.inv_sqrt(tr)?, tr);
    let half = Ser::constant(Ivl::from(0.5));
    let sagitta = match face {
        BeadFace::Arc(sagitta) => sagitta,
        BeadFace::Halves([first, second]) => {
            let m = a.add(&b, tr).times(&half, tr);
            let piece = |p: &VSer<Ivl>, q: &VSer<Ivl>, h: f64| -> Result<RowSeries> {
                let r = inv_l
                    .mul(&inv_l, tr)
                    .scale(Ivl::from(16.0) * Ivl::from(h) * Ivl::from(h), tr);
                // 1 / (1 + r)
                let root = one().add(&r, tr).inv_sqrt(tr)?;
                let g = root.mul(&root, tr);
                let w = g.scale(Ivl::from(2.0), tr).sub(&one(), tr);
                let corner = p.add(q, tr).times(&half, tr).times(&w, tr).add(
                    &toward.times(&g.scale(Ivl::from(2.0 * side * h), tr), tr),
                    tr,
                );
                Ok((corner, w))
            };
            let (c1, w1) = piece(&a, &m, first)?;
            let (c2, w2) = piece(&m, &b, second)?;
            return Ok(Some([
                (a, one()),
                (c1, w1),
                (m, one()),
                (c2, w2),
                (b, one()),
            ]));
        }
    };
    let apex = a.add(&b, tr).times(&half, tr).add(
        &toward.times(&Ser::constant(Ivl::from(side * sagitta)), tr),
        tr,
    );
    let h2 = Ivl::from(sagitta) * Ivl::from(sagitta);
    let r = inv_l.mul(&inv_l, tr).scale(h2, tr);
    let q = Ser::constant(Ivl::from(0.25)).add(&r, tr);
    let w = one().add(&r.scale(Ivl::from(4.0), tr), tr).inv_sqrt(tr)?;
    let cq = c.times(&q, tr);
    let p1 = apex.sub(&cq, tr).times(&w, tr);
    let p3 = apex.add(&cq, tr).times(&w, tr);
    Ok(Some([
        (a, one()),
        (p1, w.clone()),
        (apex, one()),
        (p3, w),
        (b, one()),
    ]))
}

/// The arc's five rows at one station, as [`arc_rows_series`] makes them (its constant
/// terms), from the feet `fa`, `fb`, the leader's direction `along` and the root `root`; and
/// the side `±1` (`None` where the chord or `along × c` vanishes, or a half turns a half
/// circle or more). Two halves' rows are [`arc_rows_series`]'s too, each corner as a point.
fn arc_rows_at(
    fa: Point3,
    fb: Point3,
    along: Vec3,
    root: Point3,
    face: BeadFace,
) -> Option<([Point3; 5], [f64; 5], f64)> {
    let c = fb - fa;
    let l2 = c.dot(c);
    let u = along.cross(c);
    let m = fa + c * 0.5;
    let toward = u.unitize().ok()?;
    let side = if toward.dot(m - root) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    if l2.is_nan() || l2 <= 0.0 {
        return None;
    }
    let sagitta = match face {
        BeadFace::Arc(sagitta) => sagitta,
        BeadFace::Halves([first, second]) => {
            let piece = |p: Point3, q: Point3, h: f64| -> Option<(Point3, f64)> {
                let r = 16.0 * h * h / l2;
                let (under, over) = (1.0 - r, 1.0 + r);
                // the half's weight at the floor `half_rows` holds it to
                let w = under / over;
                if w.is_nan() || w < MIN_HALF_WEIGHT - HALF_WEIGHT_ROUNDING {
                    return None;
                }
                let corner = p + (q - p) * 0.5 + toward * (side * 2.0 * h / under);
                Some((corner, w))
            };
            let (c1, w1) = piece(fa, m, first)?;
            let (c2, w2) = piece(m, fb, second)?;
            return Some(([fa, c1, m, c2, fb], [1.0, w1, 1.0, w2, 1.0], side));
        }
    };
    let apex = m + toward * (side * sagitta);
    let r = sagitta * sagitta / l2;
    let q = 0.25 + r;
    let w = 1.0 / (1.0 + 4.0 * r).sqrt();
    Some((
        [fa, apex - c * q, apex, apex + c * q, fb],
        [1.0, w, 1.0, w, 1.0],
        side,
    ))
}

impl FootBlend {
    /// The arc's section face certified over the stations `solved` (legs `legs`, the face
    /// `face`: one arc, or two halves, whose five rows are their two pieces'), as
    /// [`FootBlend::chord_net`] certifies the chord's, on its five rows in
    /// homogeneous form about each span's first root `c₀` ([`arc_rows_series`]): each row's
    /// point and weight the cubic Hermite through the stations' rows and their one-sided
    /// rates; on a span, with `E_p` and `E_w` the largest of the rows' point and weight bounds
    /// (each the Hermite remainder `h⁴/16 · max |r_4|`, plus the stations' rows' and rates'
    /// distance from their enclosures), the net is within `(E_p + |S − c₀| E_w) / W` of the
    /// true section, `W` the least weight (the rows' least less `E_w`), `|S − c₀|` the largest
    /// row's reach (the arc lies in its rows' hull), plus [`NET_ROUNDING`]. The net: u cubic
    /// (as the chord's), v the arc's two rational quadratic pieces. [`Chord::Over`] at the
    /// first span past `tol`, or with an infinite bound where a span is too long for its
    /// rows' enclosure (a weight or a length not proved positive): more stations narrow it;
    /// [`Chord::NotEnclosed`] where a span's feet's series are not enclosed or its side is not
    /// decided.
    ///
    /// # Errors
    ///
    /// Those of the series, the leader's derivatives and the net's construction.
    fn arc_net(
        &self,
        k: &Kernel,
        legs: [f64; 2],
        solved: &[FootStation],
        face: BeadFace,
        tol: f64,
        read: &SeriesForms<'_>,
    ) -> Result<Chord> {
        crate::profile::profile_scope!(k, "weld::foot::arc_net");
        use crate::blend::fillet_section::certificate::curve_derivs_over_about;
        use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
        use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
        // per row: the net's control points (in model space) and weights along u
        let mut rows: [(Vec<Point3>, Vec<f64>); 5] = Default::default();
        let mut knots = Vec::new();
        let mut mults = Vec::new();
        let mut bound = 0.0_f64;
        let mut size = 0.0_f64;
        let mut ahead = SpansAhead::default();
        for (j, pair) in solved.windows(2).enumerate() {
            let &[a, b] = pair else { continue };
            let h = b.t - a.t;
            let sliver = RATE_PIECE * h;
            let (Some(at_a), Some(at_b)) = (
                arc_rows_at(a.feet[0], a.feet[1], a.tangent, a.root, face),
                arc_rows_at(b.feet[0], b.feet[1], b.tangent, b.root, face),
            ) else {
                return Ok(Chord::NotEnclosed);
            };
            let side = at_a.2;
            if at_b.2 != side {
                return Ok(Chord::NotEnclosed);
            }
            let about = a.root;
            let mut series = Vec::new();
            let Some(feet) = self.next_span(k, legs, solved, j, read, &mut ahead)? else {
                return Ok(Chord::NotEnclosed);
            };
            let over = [(a.t, b.t), (a.t, a.t + sliver), (b.t - sliver, b.t)];
            for ((lo, hi), feet) in over.into_iter().zip(feet) {
                // the leader's rates alone are read: enclosed about c₀ (T348), as narrow far
                // from the origin as near it
                let d = curve_derivs_over_about(
                    &read.leader,
                    Ivl::new(lo, hi),
                    FEET_SERIES_ORDER + 1,
                    None,
                    [about.x, about.y, about.z],
                )?;
                // a span too long for its rows' enclosure: more stations
                let Some(r) = arc_rows_series(&feet, &d, side, face, about)? else {
                    return Ok(Chord::Over(f64::INFINITY));
                };
                series.push(r);
            }
            let Ok([whole, start, end]) = <[[RowSeries; 5]; 3]>::try_from(series) else {
                return Err(defect(
                    "the arc's rows were enclosed over the span and its two ends, three pieces, but not three came back",
                ));
            };
            if knots.is_empty() {
                knots.push(a.t);
                mults.push(4);
            } else if let Some(m) = mults.last_mut() {
                *m = 3;
            }
            knots.push(b.t);
            mults.push(4);
            let pt = |v: &crate::blend::fillet_section::series::VSer<Ivl>, kk: usize| {
                let [x, y, z] = &v.a;
                crate::blend::fillet_section::series::V3 {
                    x: x.at(kk, 0),
                    y: y.at(kk, 0),
                    z: z.at(kk, 0),
                }
            };
            let (mut e_p, mut e_w, mut reach, mut w_min) =
                (0.0_f64, 0.0_f64, 0.0_f64, f64::INFINITY);
            let ends = [(&start, &at_a), (&end, &at_b)];
            // each row's Hermite control points in homogeneous form about c₀: (point, weight)
            let mut controls: [[(Vec3, f64); 4]; 5] = [[(Vec3::new(0.0, 0.0, 0.0), 0.0); 4]; 5];
            for (j, ((wp, ww), control)) in whole.iter().zip(controls.iter_mut()).enumerate() {
                // the Hermite remainder of the row's point and weight
                let hp = det::powi(h, 4) / 16.0 * ivl_norm(pt(wp, 4));
                let hw = det::powi(h, 4) / 16.0 * ww.at(4, 0).mag();
                let p0 = pt(wp, 0);
                let w0 = ww.at(0, 0);
                if !w0.is_positive() {
                    return Ok(Chord::Over(f64::INFINITY));
                }
                w_min = w_min.min(w0.lo);
                reach = reach.max(ivl_norm(p0) / w0.lo);
                let mut off_p = 0.0_f64;
                let mut off_w = 0.0_f64;
                let mut ends_hw =
                    [(Vec3::new(0.0, 0.0, 0.0), 0.0, Vec3::new(0.0, 0.0, 0.0), 0.0); 2];
                for ((rows_end, at), e) in ends.iter().zip(ends_hw.iter_mut()) {
                    let (Some((sp, sw)), Some(&p), Some(&wt)) =
                        (rows_end.get(j), at.0.get(j), at.1.get(j))
                    else {
                        return Err(defect(
                            "a row of the arc lacked its end's series or value, though every end has its five",
                        ));
                    };
                    // the station's row in homogeneous form about c₀
                    let ph = (p - about) * wt;
                    let (rate_p, dp) = ivl_mid(pt(sp, 1));
                    let rw = sw.at(1, 0);
                    let (rate_w, dw) = (rw.mid(), (rw.hi - rw.mid()).max(rw.mid() - rw.lo));
                    off_p = off_p.max(ivl_off(pt(sp, 0), Point3::ZERO + ph) + h / 3.0 * dp);
                    let w_enc = sw.at(0, 0);
                    off_w =
                        off_w.max((w_enc.hi - wt).abs().max((wt - w_enc.lo).abs()) + h / 3.0 * dw);
                    *e = (ph, wt, rate_p, rate_w);
                }
                e_p = e_p.max(hp + off_p);
                e_w = e_w.max(hw + off_w);
                let [(pa, wa, ra, rwa), (pb, wb, rb, rwb)] = ends_hw;
                *control = [
                    (pa, wa),
                    (pa + ra * (h / 3.0), wa + rwa * (h / 3.0)),
                    (pb - rb * (h / 3.0), wb - rwb * (h / 3.0)),
                    (pb, wb),
                ];
            }
            let least = w_min - e_w;
            if least.is_nan() || least <= 0.0 {
                return Ok(Chord::Over(f64::INFINITY));
            }
            bound = bound.max((e_p + reach * e_w) / least);
            if bound > tol {
                return Ok(Chord::Over(bound));
            }
            size = size.max(about.max_dimension() + reach);
            for ((points, weights), control) in rows.iter_mut().zip(&controls) {
                let skip = usize::from(!points.is_empty());
                for &(ph, wt) in control.iter().skip(skip) {
                    if wt.is_nan() || wt <= 0.0 {
                        return Ok(Chord::Over(f64::INFINITY));
                    }
                    points.push(about + ph * (1.0 / wt));
                    weights.push(wt);
                }
            }
        }
        let bound = bound + NET_ROUNDING * (1.0 + size);
        let [(first, _), .., (last, _)] = &rows;
        if first.len() < 4 {
            return Ok(Chord::NotEnclosed);
        }
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for i in 0..first.len() {
            for (p, w) in &rows {
                let (Some(&pi), Some(&wi)) = (p.get(i), w.get(i)) else {
                    return Err(defect(
                        "a row of the arc's net had fewer control points than the others, though every span adds the same to each",
                    ));
                };
                points.push(pi);
                weights.push(wi);
            }
        }
        let curve = |points: &[Point3]| {
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 3,
                control_points: points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &mults,
                knots: &knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
        };
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 2,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &mults,
            v_multiplicities: &[3, 2, 3],
            u_knots: &knots,
            v_knots: &[0.0, 0.5, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            uv_domain: None,
        })?;
        Ok(Chord::Net(net, [curve(first)?, curve(last)?], bound))
    }
}

/// A foot's [`FootSeries`] over the leader's parameters `t`, `x` a proved box of the foot's
/// parameters on `support`'s form for every `t` there and `w0` an enclosure of `w = S − e`
/// there (the centred one of the piece's proof: `w` over the box would count the toe's and
/// the root's travel twice, and with it the linear part would not be proved invertible): the
/// parameters'
/// coefficients `x_k` (`k >= 1`) solved from `J x_k = −r_k`, `r_k` the equations' `k`th
/// coefficient with `x_k` left 0 and `J` their linear part, enclosed by `x_k ∈ −C r_k +
/// (I − C J) x_k` with `C` the inverse of `J`'s middle and `‖x_k‖ <= ‖C r_k‖ / (1 − q)`,
/// `q = ‖I − C J‖ < 1`; then the foot's point `S(x(t))` composed (`Σ P_ab Δu^a Δv^b / a! b!`
/// over the partials `P` enclosed on the box). Each coefficient holds the true one at every
/// `t` in `t`, the foot there being in the box. `None` where the partials are not enclosed
/// or `q` is not proved below 1.
///
/// # Errors
///
/// Those of the enclosures and the series.
fn foot_series_over(
    support: &ProofSupport,
    leader: &crate::blend::fillet_section::certificate::NurbsCurve,
    t: Ivl,
    x: [Ivl; 2],
    w0: crate::blend::fillet_section::series::V3<Ivl>,
) -> Result<Option<FootSeries>> {
    use crate::blend::fillet_section::certificate::curve_derivs_over_about;
    use crate::blend::fillet_section::series::{Ser, Trunc, VSer, V3};
    use crate::geom::krawczyk::inverse_of_columns2;
    const N: usize = FEET_SERIES_ORDER;
    let tr = Trunc::new(N, 0)?;
    let zero = V3 {
        x: Ivl::from(0.0),
        y: Ivl::from(0.0),
        z: Ivl::from(0.0),
    };
    // the form and the leader about the joint's point at t's middle ([`joint_point`]): `w`
    // reads their difference; the foot's own series has the point added back below
    let Some(about) = joint_point(leader, t.mid())? else {
        return Ok(None);
    };
    let Some(p) = support.partials_shifted(x, N, Some(about))? else {
        return Ok(None);
    };
    let d = curve_derivs_over_about(leader, t, N + 1, None, about)?;
    // the leader e and its rate e′ as series: e_k = D_k / k!, e′_k = D_(k+1) / k!
    let mut e = VSer::constant(zero);
    let mut de = VSer::constant(zero);
    let mut fact = 1.0_f64;
    for kk in 0..=N {
        if kk > 0 {
            fact *= kk as f64;
        }
        let (Some(dk), Some(dk1)) = (d.get(kk), d.get(kk + 1)) else {
            return Ok(None);
        };
        let f = Ivl::from(1.0) / Ivl::from(fact);
        for (ser, v) in [(&mut e, dk), (&mut de, dk1)] {
            for (c, vj) in ser.a.iter_mut().zip([v.x, v.y, v.z]) {
                c.set(kk, 0, vj * f);
            }
        }
    }
    // S(x0 + Δ) to order N, Δ = (du, dv) without constant terms, from the partials on the box
    let compose = |du: &Ser<Ivl>, dv: &Ser<Ivl>| -> VSer<Ivl> {
        let mut pu = vec![Ser::constant(Ivl::from(1.0))];
        let mut pv = vec![Ser::constant(Ivl::from(1.0))];
        for a in 1..=N {
            if let (Some(lu), Some(lv)) = (pu.last().cloned(), pv.last().cloned()) {
                pu.push(lu.mul_valued(du, a - 1, 1, tr));
                pv.push(lv.mul_valued(dv, a - 1, 1, tr));
            }
        }
        let mut s = VSer::constant(zero);
        let mut fa = 1.0_f64;
        for (a, pua) in pu.iter().enumerate() {
            if a > 0 {
                fa *= a as f64;
            }
            let mut fb = 1.0_f64;
            for (b, pvb) in pv.iter().enumerate().take(N - a + 1) {
                if b > 0 {
                    fb *= b as f64;
                }
                let mono = pua.mul_valued(pvb, a, b, tr);
                let f = Ivl::from(1.0) / Ivl::from(fa * fb);
                let c = p.at(a, b);
                for (o, cj) in s.a.iter_mut().zip([c.x, c.y, c.z]) {
                    o.add_scaled(&mono, cj * f, tr);
                }
            }
        }
        s
    };
    let Some(&e1) = d.get(1) else {
        return Ok(None);
    };
    let (su, sv) = (p.at(1, 0), p.at(0, 1));
    let two = Ivl::from(2.0);
    // the linear part by columns (in x_u, then x_v), and its middle's inverse by rows
    let j = [
        [idot(su, e1), two * idot(w0, su)],
        [idot(sv, e1), two * idot(w0, sv)],
    ];
    let Some(c) = inverse_of_columns2(&j.map(|col| col.map(Ivl::mid))) else {
        return Ok(None);
    };
    // I − C J, by rows, and q its row norm
    let mut m = [[Ivl::from(0.0); 2]; 2];
    let mut q = 0.0_f64;
    for (row, (mi, ci)) in m.iter_mut().zip(c).enumerate() {
        let mut sum = 0.0_f64;
        for (col, (mij, jc)) in mi.iter_mut().zip(j).enumerate() {
            let cj = Ivl::from(ci[0]) * jc[0] + Ivl::from(ci[1]) * jc[1];
            let id = if row == col { 1.0 } else { 0.0 };
            *mij = Ivl::from(id) - cj;
            sum += mij.mag();
        }
        q = q.max(sum);
    }
    // rounded up: the sum of magnitudes, and 1 − q below
    let q = crate::blend::fillet_section::interval::round_up(q * (1.0 + 4.0 * f64::EPSILON));
    if !q.is_finite() || q >= 1.0 {
        return Ok(None);
    }
    let mut du = Ser::constant(Ivl::from(0.0));
    let mut dv = Ser::constant(Ivl::from(0.0));
    for kk in 1..=N {
        let mut w = compose(&du, &dv).sub(&e, tr);
        // w's constant term the centred one
        for (c, v) in w.a.iter_mut().zip([w0.x, w0.y, w0.z]) {
            c.set(0, 0, v);
        }
        let r = [w.dot(&de, tr).at(kk, 0), w.dot(&w, tr).at(kk, 0)];
        let cr = c.map(|ci| Ivl::from(ci[0]) * r[0] + Ivl::from(ci[1]) * r[1]);
        let size = cr.iter().fold(0.0_f64, |a, x| a.max(x.mag()));
        let rho = (Ivl::from(size) / (Ivl::from(1.0) - Ivl::from(q))).hi;
        if !rho.is_finite() {
            return Ok(None);
        }
        let ball = Ivl::new(-rho, rho);
        let ([cr0, cr1], [m0, m1]) = (cr, m);
        du.set(kk, 0, Ivl::from(0.0) - cr0 + m0[0] * ball + m0[1] * ball);
        dv.set(kk, 0, Ivl::from(0.0) - cr1 + m1[0] * ball + m1[1] * ball);
    }
    let s = compose(&du, &dv);
    let mut out = [zero; N + 1];
    let [sx, sy, sz] = &s.a;
    for (kk, o) in out.iter_mut().enumerate() {
        *o = V3 {
            x: sx.at(kk, 0),
            y: sy.at(kk, 0),
            z: sz.at(kk, 0),
        };
    }
    // the foot itself: `S − about` plus `about`
    if let Some(o) = out.first_mut() {
        let [ax, ay, az] = about.map(Ivl::from);
        *o = V3 {
            x: o.x + ax,
            y: o.y + ay,
            z: o.z + az,
        };
    }
    Ok(Some(out))
}
