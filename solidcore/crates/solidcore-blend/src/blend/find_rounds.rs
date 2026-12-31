//! Not upstream: every round of a body with no history, found from its faces ([`find_rounds`]),
//! and the sets of them up to a radius that come off together ([`up_to`]).
//!
//! **A round** is a face, or the pieces of one quadric joined along smooth edges, that
//! - is swept by a circular section (a cylinder, a cone, a torus's tube, a blend by its
//!   definition, a spline whose cross sections are arcs or a blend's G1 to G3 sections),
//! - runs smoothly into faces of other surfaces along edges that run ALONG it, its rails, and
//! - turns less than half a turn from a rail on one side to a rail on the other: from the rail at
//!   section direction `u_i`, with `d_i` the way into the face, the other rail at `u_j` lies
//!   ahead, `(u_j - u_i) . d_i = sin(turn) > 0`, and the same the other way.
//!
//! So a hole, a shaft and a boss's wall are none (smooth rims run across them), nor a slot's end
//! (half a turn: the walls beside it never meet), nor a dome (one side), nor a chamfer. Which side
//! the material is on is never asked: inner and outer rounds are alike.
//!
//! One that turns more than 150 degrees is found, but not among the rounds that come off
//! ([`FoundRounds::wide`]): the end of a tapered lever is such a face as much as the round of an
//! edge under 30 degrees is, and its shape does not tell which. Taking off a lever's end draws it
//! out to a point; so these are left, and named.
//!
//! **Its radius** is the section's (a cone's: that of the ball that rolls along it, which touches
//! it square to its wall); where it varies, the largest, so a round wider than a limit
//! anywhere is over it.
//!
//! **A corner patch** is a set of joined faces that are neither flat nor rounds, smooth all round,
//! at which two rounds or more end (a ball between three rounds, a set-back corner's fill). It
//! has no radius of its own, and comes off with any round that ends in it.

use std::collections::{BTreeMap, BTreeSet};

use crate::blend::fillet_exact::class::across;
use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
use crate::blend::identify_fillet::{
    identify_fillet_u_or_v, trim_to_face, FilletIdentification, IdentifyFilletOptions,
};
use crate::blend::round_chain::{along_round, same_radius, SECTION_SINE, TANGENT_DEG};
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, face, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// How far (mm) a spline's cross section may lie from an arc and still be one: a round read from
/// a file is fitted, to about a micrometre.
const ARC_TOL: f64 = 1e-3;

/// A radius read off a section within [`ARC_TOL`] of an arc is off by up to
/// `ARC_TOL / (1 - cos(turn / 2))`: 3.5 times it over a quarter turn. Taken as 4, and as no more
/// than a hundredth of the radius, so that a tiny round is still told from one twice its size.
fn radius_tol(radius: f64) -> f64 {
    (4.0 * ARC_TOL).min(0.01 * radius)
}

/// Steps along a rail at which a radius law is read for its largest value.
const LAW_STATIONS: u32 = 16;

/// The cosine of the largest turn of a round that comes off, 150 degrees and half a degree for the
/// reading of it: the round of a 30 degree edge.
const WIDEST_COS: f64 = -0.870_355_7;

/// How far a section turns from rail to rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    /// Half a turn or more, or no two rails that face each other.
    None,
    /// Up to 150 degrees: a round.
    Round,
    /// More than that and under half a turn: a round or a designed end.
    Wide,
}

impl Turn {
    /// By the cosine of the turn, known to be under half a turn.
    fn by_cosine(cos: f64) -> Self {
        if cos < WIDEST_COS {
            Self::Wide
        } else {
            Self::Round
        }
    }
}

/// A round of a body.
#[derive(Clone, Debug, PartialEq)]
pub struct Round {
    /// Its faces: one, or the pieces of its surface.
    pub faces: BTreeSet<FaceId>,
    /// Its radius; the largest where it varies.
    pub radius: f64,
    /// How far off the radius may be: 0 where it is known, more where it was measured.
    pub radius_tol: f64,
}

/// A corner patch of a body.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    /// Its faces.
    pub faces: BTreeSet<FaceId>,
    /// The rounds that end in it, by index in [`FoundRounds::rounds`].
    pub rounds: BTreeSet<usize>,
}

/// What [`find_rounds`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoundRounds {
    /// The rounds, by their lowest face.
    pub rounds: Vec<Round>,
    /// The faces that are rounds but for their turn, over 150 degrees, by their lowest face.
    pub wide: Vec<Round>,
    /// The corner patches, by their lowest face.
    pub patches: Vec<Patch>,
    /// The vertices of each curved face.
    corners: BTreeMap<FaceId, BTreeSet<VertexId>>,
    /// The pairs of faces that meet along a smooth edge.
    smooth: BTreeSet<(FaceId, FaceId)>,
}

/// Rounds, and the corner patches between them, joined along smooth edges: they come off as one.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundSet {
    /// The faces, patches included.
    pub faces: BTreeSet<FaceId>,
    /// The rounds' radii, the smallest and the largest.
    pub radii: [f64; 2],
    /// How many rounds.
    pub rounds: usize,
    /// The sets that share a vertex with it, by index in the list it is in.
    pub beside: Vec<usize>,
}

/// What a face is swept by, before its edges are asked.
enum Section {
    /// Flat: never part of a round or a patch.
    Flat,
    /// A circular section on a quadric.
    Quadric(BlendQuadric),
    /// A blend or a spline of circular (or blend) sections: its radius, how far off that may be,
    /// and the edges along its two sides.
    Blend {
        radius: f64,
        radius_tol: f64,
        turn: Turn,
        rails: [Vec<EdgeId>; 2],
    },
    /// Curved, and no round's section: a patch, or a freeform face.
    Other,
}

/// `Ok(None)` for a refusal, the error for a stop.
fn unless_stopped<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) => Err(e),
        Err(_) => Ok(None),
    }
}

/// The edge use of `e` on face `f`.
fn use_on(b: &Brep, e: EdgeId, f: FaceId) -> Result<Option<EdgeuseId>> {
    for eu in edge::edgeuses(b, e, None, None)? {
        if eu1::face(b, eu)? == Some(f) {
            return Ok(Some(eu));
        }
    }
    Ok(None)
}

/// The largest radius law `law` of blend `f` gives along the face's own `rails`: a face cut off a
/// longer blend keeps the whole blend's law. Read at [`LAW_STATIONS`] steps along each rail and at
/// the law's knots passed between two of them. 0 for a face that is no such blend.
fn largest_of_law(k: &Kernel, b: &mut Brep, f: FaceId, rails: &[Vec<EdgeId>; 2]) -> Result<f64> {
    let mut walks: Vec<Vec<Point2>> = Vec::new();
    for &e in rails.iter().flatten() {
        let Some(eu) = use_on(b, e, f)? else { continue };
        let along = edge::interval(b, e)?;
        let mut walk = Vec::new();
        for i in 0..=LAW_STATIONS {
            let t =
                along.min() + (along.max() - along.min()) * f64::from(i) / f64::from(LAW_STATIONS);
            walk.push(evaluate_binormal(k, b, eu, t, false, &BinormalOptions::default())?.uv);
        }
        walks.push(walk);
    }
    let Some(SurfaceKind::ProceduralBlend(pb)) = face::p2::surface(b, f)?.map(Surface::kind) else {
        return Ok(0.0);
    };
    let Some(law) = &pb.def.law else {
        return Ok(0.0);
    };
    let (knots, _) = law.knots(None)?;
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return Ok(0.0);
    };
    let law = Curve::from(law.copy());
    let at = |s: f64| Ok::<_, SolidError>(law.evaluate_point(k, s)?.x.abs());
    let mut largest = 0.0_f64;
    for walk in walks {
        let mut before: Option<f64> = None;
        for uv in walk {
            let s = pb.definition_parameters(uv).x.max(first).min(last);
            largest = largest.max(at(s)?);
            // (a step over half the law is a closed blend's seam, not a walk along it)
            if let Some(p) = before.filter(|p| (s - p).abs() <= 0.5 * (last - first)) {
                for &knot in knots.iter().filter(|&&x| x > p.min(s) && x < p.max(s)) {
                    largest = largest.max(at(knot)?);
                }
            }
            before = Some(s);
        }
    }
    Ok(largest)
}

/// How far the cross section of `s` at the middle of `rail_dir` turns, from the tangents at its
/// two ends; [`Turn::None`] where its chord does not lie ahead of both, half a turn or more.
fn turn_of_section(k: &Kernel, s: &Surface, rail_dir: SurfParamType) -> Result<Turn> {
    let domain = s.natural_uv_domain_with_nurb(k)?;
    let along = if rail_dir == SurfParamType::U {
        domain.u_interval()
    } else {
        domain.v_interval()
    };
    let rib = s
        .create_iso_parametric_curve(k, rail_dir, along.mid(), EFF_ZERO, None, false)?
        .curve;
    let ends = rib.natural_interval();
    let start = rib.evaluate(k, ends.min(), 1, true, false)?;
    let end = rib.evaluate(k, ends.max(), 1, true, false)?;
    let (Some(&p), Some(&dp), Some(&q), Some(&dq)) =
        (start.first(), start.get(1), end.first(), end.get(1))
    else {
        return Ok(Turn::None);
    };
    let (Ok(chord), Ok(dp), Ok(dq)) = ((q - p).unitize(), dp.unitize(), dq.unitize()) else {
        return Ok(Turn::None);
    };
    if chord.dot(dp) <= SECTION_SINE || chord.dot(dq) <= SECTION_SINE {
        return Ok(Turn::None);
    }
    Ok(Turn::by_cosine(dp.dot(dq)))
}

/// The radius of a round's section that [`identify_fillet_u_or_v`] read, the largest where it
/// varies; `None` where the section is no round's.
fn measured_radius(id: &FilletIdentification, turn: Turn) -> Option<f64> {
    // 0 and 1 are arcs, 3 to 5 the G1 to G3 blends; 2 is straight, 6 none of them
    if turn == Turn::None || !matches!(id.cross_section, 0 | 1 | 3..=5) {
        return None;
    }
    let radius = if id.radius > 0.0 {
        id.radius
    } else {
        id.min_max_radii.map_or(0.0, |r| r.max())
    };
    (radius.is_finite() && radius > 0.0).then_some(radius)
}

/// Face `f`, on no quadric, as a round's section: read by [`identify_fillet_u_or_v`], and where
/// its surface runs on past it, again with the surface trimmed to it. The radius is the blend
/// definition's where it has one.
fn blend_section(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<Section>> {
    let (offset, has_law) = match face::p2::surface(b, f)?.map(Surface::kind) {
        // order 0 is a chamfer's chord
        Some(SurfaceKind::ProceduralBlend(pb)) if pb.def.order == 0 => return Ok(None),
        Some(SurfaceKind::ProceduralBlend(pb)) => (
            Some(pb.def.offsets[0].abs().max(pb.def.offsets[1].abs())),
            pb.def.law.is_some(),
        ),
        _ => (None, false),
    };
    let options = IdentifyFilletOptions {
        tol_3d: face::p2::tolerance(b, f)?.max(ARC_TOL),
        tangency_tol_deg: TANGENT_DEG,
        require_tangent: true,
        require_manifold: true,
        want_min_max_radii: true,
    };
    let read =
        |b: &mut Brep, rail_dir: SurfParamType| -> Result<Option<(FilletIdentification, Turn)>> {
            let id = identify_fillet_u_or_v(k, b, f, rail_dir, &options)?;
            let turn = match face::p2::surface(b, f)? {
                Some(s) if id.is_fillet => turn_of_section(k, s, rail_dir)?,
                _ => return Ok(None),
            };
            Ok(Some((id, turn)))
        };
    let mut found = Vec::new();
    let mut missed = Vec::new();
    for rail_dir in [SurfParamType::U, SurfParamType::V] {
        match unless_stopped(read(b, rail_dir))?.flatten() {
            Some(it) => found.push(it),
            None => missed.push(rail_dir),
        }
    }
    if !missed.is_empty() {
        // (rolled back: the caller's body keeps its surfaces)
        let trimmed = unless_stopped(b.with_rollback(
            |b| {
                trim_to_face(k, b, f)?;
                let mut found = Vec::new();
                for rail_dir in missed {
                    found.extend(unless_stopped(read(b, rail_dir))?.flatten());
                }
                Ok(found)
            },
            |_| false,
        ))?;
        found.extend(trimmed.into_iter().flatten());
    }
    // the radius measured across the rails so far, how far it turns, and those rails
    let mut best: Option<(f64, Turn, [Vec<EdgeId>; 2])> = None;
    for (id, turn) in found {
        let Some(measured) = measured_radius(&id, turn) else {
            continue;
        };
        // a surface round both ways (a piece of a tube) rolls with its smaller radius
        if best.as_ref().is_none_or(|(r, ..)| measured < *r) {
            best = Some((measured, turn, [id.rail_edges_min, id.rail_edges_max]));
        }
    }
    let Some((measured, turn, rails)) = best else {
        return Ok(None);
    };
    let known = if has_law {
        Some(largest_of_law(k, b, f, &rails)?)
    } else {
        offset
    };
    let (radius, radius_tol) = match known {
        Some(r) if r > 0.0 => (r, 0.0),
        _ => {
            // the surface may be a longer round's, wider past the face: its radius over the face
            let own = unless_stopped(b.with_rollback(
                |b| {
                    trim_to_face(k, b, f)?;
                    let mut least = f64::INFINITY;
                    for rail_dir in [SurfParamType::U, SurfParamType::V] {
                        if let Some((id, turn)) = unless_stopped(read(b, rail_dir))?.flatten() {
                            least = measured_radius(&id, turn).unwrap_or(least).min(least);
                        }
                    }
                    Ok(least)
                },
                |_| false,
            ))?;
            let radius = own.unwrap_or(measured).min(measured);
            (radius, radius_tol(radius))
        }
    };
    Ok(Some(Section::Blend {
        radius,
        radius_tol,
        turn,
        rails,
    }))
}

/// What face `f` is swept by.
fn section_of(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Section> {
    let Some(s) = face::p2::surface(b, f)? else {
        return Ok(Section::Other);
    };
    match s.kind() {
        SurfaceKind::Plane(_) => return Ok(Section::Flat),
        SurfaceKind::BallPatch(_) => return Ok(Section::Other),
        _ => {}
    }
    let tol = face::p2::tolerance(b, f)?.max(1e-9);
    let mid = s.natural_uv_domain_with_nurb(k)?.mid();
    if let Some(q) = unless_stopped(BlendQuadric::from_surface(k, s, mid, tol))? {
        match q.kind {
            QuadricKind::Plane => return Ok(Section::Flat),
            QuadricKind::Cylinder | QuadricKind::Cone | QuadricKind::Torus => {
                return Ok(Section::Quadric(q))
            }
            QuadricKind::Sphere => return Ok(Section::Other),
            _ => {}
        }
    }
    Ok(unless_stopped(blend_section(k, b, f))?
        .flatten()
        .unwrap_or(Section::Other))
}

/// Whether two faces' quadrics are one surface, within `tol`.
fn same_quadric(a: &BlendQuadric, b: &BlendQuadric, tol: f64) -> bool {
    let between = b.point - a.point;
    a.kind == b.kind
        // (a cone's apex and angle say it all)
        && (a.kind == QuadricKind::Cone || same_radius(a.radius, b.radius))
        && same_radius(a.tube, b.tube)
        && (a.angle - b.angle).abs() <= EFF_ZERO_SQRT
        && a.dir.dot(b.dir).abs() >= 1.0 - EFF_ZERO_SQRT
        && match a.kind {
            QuadricKind::Cylinder => across(between, a.dir).length() <= tol,
            _ => between.length() <= tol,
        }
}

/// A place on a quadric round's rail: the unit direction from the section's centre there and the
/// unit way into the face, both in the section's own plane, and the section's radius. The plane is
/// square to the axis for a cylinder and a cone (whose section is taken as the circle about its
/// axis); a torus's turns about its axis with the place, so there both are given in its own
/// coordinates: away from the axis, and along it.
struct Rail {
    out: Vec3,
    into: Vec3,
    radius: f64,
    /// How far off the radius may be.
    radius_tol: f64,
}

/// The rail of quadric `q` along edge `e` of its face `f`, or `None` where `e` runs across the
/// round or at a slant to it.
fn rail_of(
    k: &Kernel,
    b: &mut Brep,
    q: &BlendQuadric,
    e: EdgeId,
    f: FaceId,
) -> Result<Option<Rail>> {
    let Some(eu) = use_on(b, e, f)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let at = evaluate_binormal(k, b, eu, interval.mid(), false, &BinormalOptions::default())?;
    let (Ok(t), Some(along)) = (at.tangent.unitize(), along_round(q, at.point)) else {
        return Ok(None);
    };
    if across(t, along).length() > SECTION_SINE {
        return Ok(None);
    }
    let radial = |p: Point3| across(p - q.point, q.dir);
    // a cone's radius is read at places on the edge, as good as the edge is
    let mut radius_tol = 0.0;
    let (out, into, radius) = if q.kind == QuadricKind::Torus {
        let Ok(r) = radial(at.point).unitize() else {
            return Ok(None);
        };
        let own = |v: Vec3| Vec3::new(v.dot(r), v.dot(q.dir), 0.0);
        let out = at.point - (q.point + r * q.radius);
        (own(out), own(at.binormal), q.tube)
    } else {
        // a cone widens away from its apex: the ball at the wider end of the rail, whose centre
        // is on the axis and which touches the cone square to its wall
        let mut radius = q.radius;
        if q.kind == QuadricKind::Cone {
            let lean = along.dot(q.dir).abs();
            if lean <= EFF_ZERO_SQRT {
                return Ok(None);
            }
            radius = 0.0;
            radius_tol = edge::tolerance(b, e)?.max(EFF_ZERO_SQRT) / lean;
            for t in [interval.min(), interval.max()] {
                let p = evaluate_binormal(k, b, eu, t, false, &BinormalOptions::default())?.point;
                radius = radius.max(radial(p).length() / lean);
            }
        }
        (radial(at.point), across(at.binormal, q.dir), radius)
    };
    let (Ok(out), Ok(into)) = (out.unitize(), into.unitize()) else {
        return Ok(None);
    };
    Ok(Some(Rail {
        out,
        into,
        radius,
        radius_tol,
    }))
}

/// How far the section turns between two of `rails` that face each other across less than half a
/// turn (the module's rule); the least of them where there are several. Half a turn is told to
/// 2 degrees, as a rail's direction is; how little a round turns has no such limit, only that the
/// two rails are not one place.
fn turn_between(rails: &[Rail]) -> Turn {
    let ahead = |a: &Rail, b: &Rail| {
        let past_a_quarter = a.out.dot(b.out) < 0.0;
        let least = if past_a_quarter {
            SECTION_SINE
        } else {
            EFF_ZERO_SQRT
        };
        (b.out - a.out).dot(a.into) > least
    };
    let mut turn = Turn::None;
    for (i, a) in rails.iter().enumerate() {
        for b in rails.iter().skip(i + 1) {
            if ahead(a, b) && ahead(b, a) {
                turn = Turn::by_cosine(a.out.dot(b.out));
                if turn == Turn::Round {
                    return turn;
                }
            }
        }
    }
    turn
}

/// `faces` joined through `next`, set by set, each by its lowest face.
fn joined(
    faces: &BTreeSet<FaceId>,
    next: impl Fn(FaceId, FaceId) -> bool,
    beside: &BTreeMap<FaceId, Vec<(EdgeId, FaceId)>>,
) -> Vec<BTreeSet<FaceId>> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &start in faces {
        if !seen.insert(start) {
            continue;
        }
        let mut set = BTreeSet::from([start]);
        let mut visit = vec![start];
        while let Some(f) = visit.pop() {
            for &(_, g) in beside.get(&f).into_iter().flatten() {
                if faces.contains(&g) && next(f, g) && seen.insert(g) {
                    set.insert(g);
                    visit.push(g);
                }
            }
        }
        out.push(set);
    }
    out
}

/// Every round of `b` and the corner patches between them (the module's rule). `b` is taken
/// mutably only because reading it may build missing UV trims.
///
/// # Errors
/// Those of the reads of its topology; a stop. A face whose surface cannot be read as a round's
/// is none.
pub fn find_rounds(k: &Kernel, b: &mut Brep) -> Result<FoundRounds> {
    let mut sections: BTreeMap<FaceId, Section> = BTreeMap::new();
    for f in crate::topology::brep::p1::faces(b, None)? {
        let section = section_of(k, b, f)?;
        sections.insert(f, section);
    }
    // each curved face's smooth edges with the face across, and whether it has an edge that is not
    let mut beside: BTreeMap<FaceId, Vec<(EdgeId, FaceId)>> = BTreeMap::new();
    let mut sharp: BTreeSet<FaceId> = BTreeSet::new();
    let mut tangent: BTreeMap<EdgeId, bool> = BTreeMap::new();
    let mut corners: BTreeMap<FaceId, BTreeSet<VertexId>> = BTreeMap::new();
    for (&f, section) in &sections {
        if matches!(section, Section::Flat) {
            continue;
        }
        for e in face::p4::edges(b, f, None, false, None)? {
            let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
            corners
                .entry(f)
                .or_default()
                .extend(ends.into_iter().flatten());
            let faces = edge::faces(b, e, None)?;
            let other = faces.iter().copied().find(|&g| g != f);
            let Some(g) = other else {
                // a seam has the face on both sides; an open edge has nothing across it
                if !edge::is_manifold(b, e)? {
                    sharp.insert(f);
                }
                continue;
            };
            let smooth = if let Some(&t) = tangent.get(&e) {
                t
            } else {
                let t = unless_stopped(edge::is_tangent_edge(k, b, e, TANGENT_DEG, false))?
                    .unwrap_or(false);
                tangent.insert(e, t);
                t
            };
            if smooth {
                beside.entry(f).or_default().push((e, g));
            } else {
                sharp.insert(f);
            }
        }
    }
    let smooth: BTreeSet<(FaceId, FaceId)> = beside
        .iter()
        .flat_map(|(&f, to)| to.iter().map(move |&(_, g)| (f.min(g), f.max(g))))
        .collect();

    let mut rounds: Vec<Round> = Vec::new();
    let mut wide: Vec<Round> = Vec::new();
    // the edges that run along a round: any other smooth edge of it is its end
    let mut rails: BTreeSet<EdgeId> = BTreeSet::new();
    let quadric = |f: FaceId| match sections.get(&f) {
        Some(Section::Quadric(q)) => Some(q),
        _ => None,
    };
    let on_quadrics: BTreeSet<FaceId> = sections
        .keys()
        .copied()
        .filter(|&f| quadric(f).is_some())
        .collect();
    let tol = b.edge_list().iter().try_fold(1e-6_f64, |t, &e| {
        Ok::<_, SolidError>(t.max(edge::tolerance(b, e)?))
    })?;
    let one_surface = |f: FaceId, g: FaceId| matches!((quadric(f), quadric(g)), (Some(a), Some(b)) if same_quadric(a, b, tol));
    for set in joined(&on_quadrics, one_surface, &beside) {
        let mut found = Vec::new();
        let mut edges = Vec::new();
        // one quadric for the set, so its rails share one section plane's axes
        let Some(q) = set.first().and_then(|&f| quadric(f)) else {
            continue;
        };
        for &f in &set {
            for &(e, g) in beside.get(&f).into_iter().flatten() {
                if set.contains(&g) {
                    continue;
                }
                if let Some(rail) = unless_stopped(rail_of(k, b, q, e, f))?.flatten() {
                    found.push(rail);
                    edges.push(e);
                }
            }
        }
        let round = Round {
            faces: set,
            radius: found.iter().fold(0.0, |r, rail| rail.radius.max(r)),
            radius_tol: found.iter().fold(0.0, |r, rail| rail.radius_tol.max(r)),
        };
        match turn_between(&found) {
            Turn::None => {}
            Turn::Wide => wide.push(round),
            Turn::Round => {
                rails.extend(edges);
                rounds.push(round);
            }
        }
    }
    for (&f, section) in &sections {
        let Section::Blend {
            radius,
            radius_tol,
            turn,
            rails: sides,
        } = section
        else {
            continue;
        };
        // a rail against a spline of its own radius is the split of one round, not a support
        let rolls = |e: &EdgeId| {
            beside.get(&f).into_iter().flatten().any(|&(x, g)| {
                x == *e
                    && !matches!(sections.get(&g), Some(Section::Blend { radius: r, radius_tol: t, .. })
                        if (r - radius).abs() <= radius_tol.max(*t))
            })
        };
        if sides.iter().all(|side| side.iter().any(rolls)) {
            let round = Round {
                faces: BTreeSet::from([f]),
                radius: *radius,
                radius_tol: *radius_tol,
            };
            if *turn == Turn::Wide {
                wide.push(round);
            } else {
                rails.extend(sides.iter().flatten().copied());
                rounds.push(round);
            }
        }
    }
    rounds.sort_by_key(|r| r.faces.first().copied());
    wide.sort_by_key(|r| r.faces.first().copied());

    let round_of: BTreeMap<FaceId, usize> = rounds
        .iter()
        .enumerate()
        .flat_map(|(i, r)| r.faces.iter().map(move |&f| (f, i)))
        .collect();
    let ends_left: BTreeSet<FaceId> = wide.iter().flat_map(|r| r.faces.iter().copied()).collect();
    let others: BTreeSet<FaceId> = sections
        .iter()
        .filter(|(f, s)| {
            !matches!(s, Section::Flat) && !round_of.contains_key(*f) && !ends_left.contains(*f)
        })
        .map(|(&f, _)| f)
        .collect();
    let patches = joined(&others, |_, _| true, &beside)
        .into_iter()
        .filter(|set| set.is_disjoint(&sharp))
        .filter_map(|faces| {
            let ends: BTreeSet<usize> = faces
                .iter()
                .flat_map(|f| beside.get(f).into_iter().flatten())
                .filter(|(e, _)| !rails.contains(e))
                .filter_map(|(_, g)| round_of.get(g).copied())
                .collect();
            (ends.len() >= 2).then_some(Patch {
                faces,
                rounds: ends,
            })
        })
        .collect();
    Ok(FoundRounds {
        rounds,
        wide,
        patches,
        corners,
        smooth,
    })
}

/// Whether a round's radius is `limit` or less, as near as its radius is known.
fn within(r: &Round, limit: f64) -> bool {
    r.radius <= limit + r.radius_tol || same_radius(r.radius, limit)
}

/// The rounds of `found` of radius `limit` or less, with the corner patches they end in, joined
/// into the sets that come off together, by their lowest face.
#[must_use]
pub fn up_to(found: &FoundRounds, limit: f64) -> Vec<RoundSet> {
    let chosen: BTreeSet<usize> = found
        .rounds
        .iter()
        .enumerate()
        .filter(|(_, r)| within(r, limit))
        .map(|(i, _)| i)
        .collect();
    let mut faces: BTreeSet<FaceId> = BTreeSet::new();
    for r in chosen.iter().filter_map(|&i| found.rounds.get(i)) {
        faces.extend(&r.faces);
    }
    for p in &found.patches {
        if !p.rounds.is_disjoint(&chosen) {
            faces.extend(&p.faces);
        }
    }
    let mut next: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
    for &(f, g) in &found.smooth {
        if faces.contains(&f) && faces.contains(&g) {
            next.entry(f).or_default().push(g);
            next.entry(g).or_default().push(f);
        }
    }
    let mut left = faces;
    let mut sets = Vec::new();
    while let Some(start) = left.pop_first() {
        let mut set = BTreeSet::from([start]);
        let mut visit = vec![start];
        while let Some(f) = visit.pop() {
            for &g in next.get(&f).into_iter().flatten() {
                if left.remove(&g) {
                    set.insert(g);
                    visit.push(g);
                }
            }
        }
        let radii: Vec<f64> = chosen
            .iter()
            .filter_map(|&i| found.rounds.get(i))
            .filter(|r| !r.faces.is_disjoint(&set))
            .map(|r| r.radius)
            .collect();
        sets.push(RoundSet {
            faces: set,
            radii: [
                radii.iter().copied().fold(f64::INFINITY, f64::min),
                radii.iter().copied().fold(0.0, f64::max),
            ],
            rounds: radii.len(),
            beside: Vec::new(),
        });
    }
    // which sets each vertex is on
    let mut at: BTreeMap<VertexId, BTreeSet<usize>> = BTreeMap::new();
    for (i, set) in sets.iter().enumerate() {
        for &v in set
            .faces
            .iter()
            .filter_map(|f| found.corners.get(f))
            .flatten()
        {
            at.entry(v).or_default().insert(i);
        }
    }
    let mut beside: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for on in at.values() {
        for &i in on {
            let others = on.iter().copied().filter(|&j| j != i);
            beside.entry(i).or_default().extend(others);
        }
    }
    for (i, set) in sets.iter_mut().enumerate() {
        set.beside = beside.remove(&i).into_iter().flatten().collect();
    }
    sets
}

/// The faces of `found` of radius `limit` or less that turn too far to be taken for rounds
/// ([`FoundRounds::wide`]), each a set of its own.
#[must_use]
pub fn wide_up_to(found: &FoundRounds, limit: f64) -> Vec<RoundSet> {
    found
        .wide
        .iter()
        .filter(|r| within(r, limit))
        .map(|r| RoundSet {
            faces: r.faces.clone(),
            radii: [r.radius, r.radius],
            rounds: 1,
            beside: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::sqrt;

    /// A rail at `out` with the face going `into`, both in the xy plane.
    fn rail(out: [f64; 2], into: [f64; 2]) -> Rail {
        Rail {
            out: Vec3::new(out[0], out[1], 0.0),
            into: Vec3::new(into[0], into[1], 0.0),
            radius: 1.0,
            radius_tol: 0.0,
        }
    }

    /// A quarter turn from +x to +y has its rails facing each other; the three quarters left of
    /// the same circle, half a circle (a slot's end) and one rail alone do not.
    #[test]
    fn only_rails_less_than_half_a_turn_apart_make_a_round() {
        let quarter = [rail([1.0, 0.0], [0.0, 1.0]), rail([0.0, 1.0], [1.0, 0.0])];
        assert_eq!(turn_between(&quarter), Turn::Round);
        let rest = [rail([1.0, 0.0], [0.0, -1.0]), rail([0.0, 1.0], [-1.0, 0.0])];
        assert_eq!(turn_between(&rest), Turn::None);
        let half = [rail([1.0, 0.0], [0.0, 1.0]), rail([-1.0, 0.0], [0.0, 1.0])];
        assert_eq!(turn_between(&half), Turn::None);
        assert_eq!(turn_between(&quarter[..1]), Turn::None);
        assert_eq!(turn_between(&[]), Turn::None);
    }

    /// The round of a 30 degree edge turns 150 degrees and is one. The 3 mm end of a lever whose
    /// other end, 40 mm away, is 10 mm turns `180 - 2 asin(7 / 40)` = 159.8 degrees and is not.
    #[test]
    fn a_turn_over_150_degrees_is_no_round_to_take_off() {
        // the rails at +-half the turn from +x, the face between them over +x
        let turned = |cos: f64, sin: f64| {
            turn_between(&[rail([cos, sin], [sin, -cos]), rail([cos, -sin], [sin, cos])])
        };
        // cos 75 and sin 75 degrees
        assert_eq!(turned(0.258_819_045, 0.965_925_826), Turn::Round);
        let sin = 7.0 / 40.0;
        assert_eq!(turned(sin, sqrt(1.0 - sin * sin)), Turn::Wide);
    }

    /// Between two faces that meet at 1 degree the round turns 1 degree, less than the 2 degrees
    /// to which half a turn is told, and is one. 179 degrees is half a turn to that; two pieces of
    /// one rail, that go into the face the same way, are no two sides.
    #[test]
    fn a_round_may_turn_as_little_as_it_likes() {
        // sin and cos of half a degree
        let (sin, cos) = (0.008_726_535_498, 0.999_961_923_064);
        let turned = |c: f64, s: f64| turn_between(&[rail([c, s], [s, -c]), rail([c, -s], [s, c])]);
        assert_eq!(turned(cos, sin), Turn::Round);
        assert_eq!(turned(sin, cos), Turn::None);
        let one_side = [rail([cos, sin], [sin, -cos]), rail([cos, sin], [sin, -cos])];
        assert_eq!(turn_between(&one_side), Turn::None);
    }

    fn faces(of: &[u32]) -> BTreeSet<FaceId> {
        of.iter().map(|&i| FaceId::from_index(i)).collect()
    }

    fn round(face: u32, radius: f64) -> Round {
        Round {
            faces: faces(&[face]),
            radius,
            radius_tol: 0.0,
        }
    }

    /// Rounds 0 (2 mm), 1 (2 mm) and 2 (8 mm) end in patch 3; round 4 (2 mm) stands alone.
    /// Up to 2 mm: 0 and 1 with the patch, and 4; the 8 mm round stays. Up to 1 mm: none.
    #[test]
    fn a_patch_goes_with_the_rounds_that_end_in_it() {
        let pair = |a: u32, b: u32| (FaceId::from_index(a), FaceId::from_index(b));
        let found = FoundRounds {
            rounds: vec![round(0, 2.0), round(1, 2.0), round(2, 8.0), round(4, 2.0)],
            wide: vec![round(5, 2.0)],
            // faces 1 and 4 share a vertex
            corners: [(0, 0), (1, 1), (4, 1), (5, 2)]
                .map(|(f, v)| {
                    let v = BTreeSet::from([VertexId::from_index(v)]);
                    (FaceId::from_index(f), v)
                })
                .into(),
            patches: vec![Patch {
                faces: faces(&[3]),
                rounds: BTreeSet::from([0, 1, 2]),
            }],
            smooth: BTreeSet::from([pair(0, 3), pair(1, 3), pair(2, 3)]),
        };
        let sets = up_to(&found, 2.0);
        let got: Vec<_> = sets.iter().map(|s| (s.faces.clone(), s.rounds)).collect();
        assert_eq!(got, [(faces(&[0, 1, 3]), 2), (faces(&[4]), 1)]);
        assert_eq!(sets[0].radii, [2.0, 2.0]);
        assert_eq!((&sets[0].beside, &sets[1].beside), (&vec![1], &vec![0]));
        assert_eq!(wide_up_to(&found, 2.0)[0].faces, faces(&[5]));
        assert!(up_to(&found, 1.0).is_empty() && wide_up_to(&found, 1.0).is_empty());
        assert_eq!(up_to(&found, 8.0)[0].faces, faces(&[0, 1, 2, 3]));
    }
}
