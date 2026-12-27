//! Booleans of planar regions (lines, circular arcs and free-form curves) on scx's planar
//! arrangement (`scx_planar::boolean_chorded`, `boolean_with_sources`), and the extrusion of
//! planar material from them. The result's boundaries are the operands' curves, cut at their
//! crossings and never refitted. Also the channel fill and bridge (`scx_planar::fill`,
//! `scx_planar::bridge`) and a body's planar faces and plane sections (`scx_boolean`).

use solidcraft_geom::prelude::*;
use solidcraft_values::{Plane, Region2, Seg2, Vec2};

use crate::body::Body;
use crate::{BoolOp, KernelError, Result};

const MAX_PLANAR_SEGMENTS: usize = 8192;

/// How far a free-form boundary may be replaced by lines and arcs where a caller needs lines and
/// arcs only (sheet metal's flat patterns, mm). The booleans here keep free-form curves exact.
pub const PLANAR_FIT_TOL: f64 = 1e-3;

/// Which loop of an input region supplied a boundary segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BoundaryLoop {
    /// The region's outer loop.
    Outer,
    /// A hole, by its index in the input region.
    Hole(usize),
}

/// The input boundary an output segment of [`planar_regions_boolean_with_history`] lies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct InputBoundary {
    /// Zero for the first operand, one for the second.
    pub operand: usize,
    /// Region index within that operand.
    pub region: usize,
    /// The input loop.
    pub loop_kind: BoundaryLoop,
    /// Segment index within that loop, as given.
    pub segment: usize,
    /// The output segment is the whole of this input segment.
    pub whole: bool,
}

/// A planar result with each boundary segment's input sources (`None`: unknown).
#[derive(Clone, Debug, PartialEq)]
pub struct RegionWithHistory {
    /// The region, as [`planar_regions_boolean`] gives it.
    pub region: Region2,
    /// One entry per outer segment.
    pub outer: Vec<Option<Vec<InputBoundary>>>,
    /// One loop per hole, one entry per segment.
    pub holes: Vec<Vec<Option<Vec<InputBoundary>>>>,
}

/// SolidCraft's profile values as scx's loose and checked profiles, and back.
pub(crate) mod loose {
    use scx_num::frame::Sense;
    use scx_num::vector2d::Point2;
    use scx_planar::Segment;
    use solidcraft_math::det::DetMath as _;
    use solidcraft_values::{Loop2, Region2, Seg2, Vec2};

    use crate::{KernelError, Result};

    pub(crate) fn p(v: Vec2) -> Point2 {
        Point2::new(v.x, v.y)
    }

    pub(crate) fn v(p: Point2) -> Vec2 {
        Vec2::new(p.x, p.y)
    }

    /// `s` as scx's loose segment.
    pub(crate) fn seg(s: &Seg2) -> Result<scx_profile::Seg2> {
        Ok(match *s {
            Seg2::Line { a, b } => scx_profile::Seg2::Line { a: p(a), b: p(b) },
            Seg2::Arc { center, radius, start, sweep } => scx_profile::Seg2::Arc { centre: p(center), radius, start, sweep },
            Seg2::Cubic { p0, p1, p2, p3 } => scx_profile::Seg2::Cubic { p0: p(p0), p1: p(p1), p2: p(p2), p3: p(p3) },
            Seg2::Conic { a, apex, b, w } => scx_profile::Seg2::Conic { a: p(a), apex: p(apex), b: p(b), w },
            Seg2::Bezier { n, p: ctrl } => {
                let pts: Vec<Point2> = ctrl.iter().take(usize::from(n) + 1).map(|q| p(*q)).collect();
                scx_profile::Seg2::Bezier(scx_profile::Bezier::new(&pts).map_err(|e| KernelError::Invalid(format!("profile Bézier: {e}")))?)
            }
        })
    }

    /// scx's loose segment as SolidCraft's.
    pub(crate) fn seg_from(s: &scx_profile::Seg2) -> Result<Seg2> {
        Ok(match *s {
            scx_profile::Seg2::Line { a, b } => Seg2::Line { a: v(a), b: v(b) },
            scx_profile::Seg2::Arc { centre, radius, start, sweep } => Seg2::Arc { center: v(centre), radius, start, sweep },
            scx_profile::Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: v(p0), p1: v(p1), p2: v(p2), p3: v(p3) },
            scx_profile::Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: v(a), apex: v(apex), b: v(b), w },
            scx_profile::Seg2::Bezier(b) => bezier(b.controls())?,
        })
    }

    fn bezier(controls: &[Point2]) -> Result<Seg2> {
        match *controls {
            [a, b] => Ok(Seg2::Line { a: v(a), b: v(b) }),
            [p0, p1, p2] => {
                // A quadratic as the cubic it is.
                let (q1, q2) = (v(p0) + (v(p1) - v(p0)) * (2.0 / 3.0), v(p2) + (v(p1) - v(p2)) * (2.0 / 3.0));
                Ok(Seg2::Cubic { p0: v(p0), p1: q1, p2: q2, p3: v(p2) })
            }
            [p0, p1, p2, p3] => Ok(Seg2::Cubic { p0: v(p0), p1: v(p1), p2: v(p2), p3: v(p3) }),
            _ => {
                let n = controls.len().saturating_sub(1);
                if !(4..=solidcraft_values::MAX_BEZIER_DEGREE).contains(&n) {
                    return Err(KernelError::Failed(format!("a Bézier of degree {n}")));
                }
                let mut ctrl = [Vec2::ZERO; solidcraft_values::MAX_BEZIER_CTRL];
                for (slot, q) in ctrl.iter_mut().zip(controls) {
                    *slot = v(*q);
                }
                Ok(Seg2::Bezier { n: u8::try_from(n).map_err(|_| KernelError::Failed("a Bézier's degree".into()))?, p: ctrl })
            }
        }
    }

    pub(crate) fn lp(l: &Loop2) -> Result<scx_profile::Loop2> {
        Ok(scx_profile::Loop2 { segs: l.segs.iter().map(seg).collect::<Result<_>>()? })
    }

    /// `r` as scx's loose region.
    pub(crate) fn region(r: &Region2) -> Result<scx_profile::Region2> {
        Ok(scx_profile::Region2::new(lp(&r.outer)?, r.holes.iter().map(lp).collect::<Result<_>>()?))
    }

    /// `r` as scx's checked region at `res`, read at that resolution's zone ([`checked_read`]).
    pub(crate) fn checked(r: &Region2, res: scx_num::units::Resolution) -> Result<scx_planar::Region> {
        checked_read(r, res.zone(), res)
    }

    /// `r` as scx's checked region at `res`, its loops read at `read` as the pin's reader
    /// (`region_loops_with_data`) does: segments shorter than the read merged away, a loop
    /// through a point twice split into loops pinched there, circles and half-turn cubics redrawn
    /// (`scx_planar::Region::from_loose_drawn`, sc-911 G9).
    pub(crate) fn checked_read(r: &Region2, read: scx_num::units::Length, res: scx_num::units::Resolution) -> Result<scx_planar::Region> {
        scx_planar::Region::from_loose_drawn(&region(r)?, read, res).map_err(|e| KernelError::Invalid(format!("profile: {e}")))
    }

    /// The angle of `q` about `c`.
    fn angle(c: Point2, q: Point2) -> f64 {
        (q.y - c.y).det_atan2(q.x - c.x)
    }

    /// A checked segment as SolidCraft's: one segment, or for an ellipse arc the conic arcs of
    /// at most a quarter turn each it is made of.
    pub(crate) fn segment(s: &Segment) -> Result<Vec<Seg2>> {
        use std::f64::consts::{FRAC_PI_2, TAU};
        Ok(match *s {
            Segment::Line { start, end } => vec![Seg2::Line { a: v(start), b: v(end) }],
            Segment::Arc { centre, start, end, sense } => {
                let radius = (start - centre).length();
                let a0 = angle(centre, start);
                let mut sweep = angle(centre, end) - a0;
                if sense == Sense::Forward {
                    while sweep <= 0.0 {
                        sweep += TAU;
                    }
                } else {
                    while sweep >= 0.0 {
                        sweep -= TAU;
                    }
                }
                vec![Seg2::Arc { center: v(centre), radius, start: a0, sweep }]
            }
            Segment::Circle { centre, radius, seam, sense } => {
                let sweep = if sense == Sense::Forward { TAU } else { -TAU };
                let at = seam.as_vec();
                vec![Seg2::Arc { center: v(centre), radius, start: at.y.det_atan2(at.x), sweep }]
            }
            Segment::Ellipse { centre, major, ratio, start, end, .. } => {
                let (phi, sweep) = s.ellipse_angles().ok_or_else(|| KernelError::Failed("an ellipse arc's angles".into()))?;
                let minor = scx_num::vector2d::Vec2::new(-major.y, major.x) * ratio;
                let at = |t: f64, scale: f64| v(centre + (major * t.det_cos() + minor * t.det_sin()) * scale);
                // A quarter turn read back a hair over (its angles rounded) is still one conic.
                let n = (sweep.abs() / FRAC_PI_2 - 1e-9).ceil().max(1.0) as usize;
                let step = sweep / n as f64;
                let w = (step * 0.5).det_cos();
                (0..n)
                    .map(|i| {
                        let t = phi + step * i as f64;
                        let a = if i == 0 { v(start) } else { at(t, 1.0) };
                        let b = if i + 1 == n { v(end) } else { at(t + step, 1.0) };
                        Seg2::Conic { a, apex: at(t + step * 0.5, 1.0 / w), b, w }
                    })
                    .collect()
            }
            Segment::Cubic { start, c1, c2, end } => vec![Seg2::Cubic { p0: v(start), p1: v(c1), p2: v(c2), p3: v(end) }],
            Segment::Conic { start, apex, end, weight } => vec![Seg2::Conic { a: v(start), apex: v(apex), b: v(end), w: weight }],
            Segment::Bezier(b) => vec![bezier(b.controls())?],
            _ => return Err(KernelError::Failed(format!("a {} segment", s.kind()))),
        })
    }

    /// A checked loop's segments as SolidCraft's loop, with for each of its segments how many
    /// SolidCraft segments it became.
    fn loop_of(segs: &[Segment]) -> Result<(Loop2, Vec<usize>)> {
        let mut out = Vec::with_capacity(segs.len());
        let mut counts = Vec::with_capacity(segs.len());
        for s in segs {
            let made = segment(s)?;
            counts.push(made.len());
            out.extend(made);
        }
        Ok((Loop2 { segs: out }, counts))
    }

    /// A checked region as SolidCraft's, with each loop's counts ([`loop_of`]).
    pub(crate) fn region_from_counted(r: &scx_planar::Region) -> Result<(Region2, Vec<Vec<usize>>)> {
        let (outer, oc) = loop_of(r.outer().segments())?;
        let mut holes = Vec::with_capacity(r.holes().len());
        let mut counts = vec![oc];
        for h in r.holes() {
            let (l, c) = loop_of(h.segments())?;
            holes.push(l);
            counts.push(c);
        }
        Ok((Region2 { outer, holes }, counts))
    }

    /// A checked region as SolidCraft's.
    pub(crate) fn region_from(r: &scx_planar::Region) -> Result<Region2> {
        region_from_counted(r).map(|(r, _)| r)
    }
}

/// Runs `f` with a work budget and the current call's stop.
fn metered<T>(f: impl FnOnce(&mut scx_num::budget::Budget, &scx_num::budget::Stop) -> T) -> T {
    let stop = crate::scx::call_stop();
    let mut budget = crate::scx::budget();
    f(&mut budget, &stop)
}

fn resolution(tolerance: f64) -> Result<scx_num::units::Resolution> {
    if !(tolerance.is_finite() && (1e-9..=1.0).contains(&tolerance)) {
        return Err(KernelError::Invalid("planar boolean tolerance must be finite and between 1e-9 and 1 mm".into()));
    }
    scx_num::units::Resolution::new(scx_num::units::Length::from_mm(tolerance))
        .ok_or_else(|| KernelError::Invalid("planar boolean tolerance must be finite and between 1e-9 and 1 mm".into()))
}

fn region_op(op: BoolOp) -> scx_planar::RegionOp {
    match op {
        BoolOp::Union => scx_planar::RegionOp::Union,
        BoolOp::Cut => scx_planar::RegionOp::Subtract,
        BoolOp::Intersect => scx_planar::RegionOp::Intersect,
    }
}

fn planar_error(e: scx_planar::RegionBooleanError) -> KernelError {
    use scx_planar::RegionBooleanError as E;
    match e {
        E::Stopped => KernelError::Stopped("planar regions: stopped".into()),
        E::Defect => KernelError::Internal(format!("planar regions: {e}")),
        E::Pinched | E::Undecided | E::TouchAtResolution | E::GeneralCurve => KernelError::Invalid(format!("planar boolean: {e}")),
        e => KernelError::Failed(format!("planar regions: {e}")),
    }
}

/// The operands of a planar boolean, read at `read` and checked at `res`.
fn checked_all(regions: &[Region2], read: scx_num::units::Length, res: scx_num::units::Resolution) -> Result<Vec<scx_planar::Region>> {
    regions.iter().map(|r| loose::checked_read(r, read, res)).collect()
}

/// The pieces of the planar boolean `op` of `a` and `b`, with sources when `sources`.
fn arrange(a: &[Region2], b: &[Region2], op: BoolOp, tolerance: f64, sources: bool) -> Result<Vec<scx_planar::RegionPiece>> {
    // The pin's two scales: the operands' loops are read at the call's tolerance (closure within
    // ten of it, repeats), then built and combined at the kernel's fixed resolution (the pin's
    // zone 1e-5), so a sliver the tolerance would merge is still decided (sc-911 G9, PF4662).
    let read = resolution(tolerance)?.zone();
    let res = scx_num::units::Resolution::DEFAULT;
    check_regions(a.iter().chain(b), tolerance)?;
    let (ca, cb) = (checked_all(a, read, res)?, checked_all(b, read, res)?);
    let (ra, rb): (Vec<&scx_planar::Region>, Vec<&scx_planar::Region>) = (ca.iter().collect(), cb.iter().collect());
    metered(|budget, stop| {
        if sources {
            scx_planar::boolean_with_sources(&ra, &rb, region_op(op), res, budget, stop)
        } else {
            scx_planar::boolean_chorded(&ra, &rb, region_op(op), res, budget, stop)
        }
    })
    .map_err(planar_error)
}

/// Boolean of planar regions bounded by straight lines, circular arcs and free-form segments,
/// exact: every boundary of the result is a piece of a boundary of `a` or `b`, cut where it
/// crosses the other. Disjoint results and retained islands are returned as separate regions, in
/// a canonical order. `tolerance` (mm, 1e-9 to 1) is how far apart a loop's segments may end and
/// still close it. scx's (`scx_planar::boolean_chorded`).
pub fn planar_regions_boolean(a: &[Region2], b: &[Region2], op: BoolOp, tolerance: f64) -> Result<Vec<Region2>> {
    crate::guard("planar region boolean", || arrange(a, b, op, tolerance, false)?.iter().map(|p| loose::region_from(&p.region)).collect())
}

/// The same planar boolean, with each result boundary's exact input sources alongside its
/// segments (`scx_planar::boolean_with_sources`). Unknown sources remain unknown; callers must
/// not use them as certified names.
pub fn planar_regions_boolean_with_history(a: &[Region2], b: &[Region2], op: BoolOp, tolerance: f64) -> Result<Vec<RegionWithHistory>> {
    crate::guard("planar region boolean", || {
        let pieces = arrange(a, b, op, tolerance, true)?;
        let source = |s: &scx_planar::SegmentSource| InputBoundary {
            operand: match s.operand {
                scx_planar::Which::A => 0,
                scx_planar::Which::B => 1,
            },
            region: s.region,
            loop_kind: match s.in_loop {
                scx_planar::LoopId::Outer => BoundaryLoop::Outer,
                scx_planar::LoopId::Hole(i) => BoundaryLoop::Hole(i),
            },
            segment: s.segment,
            whole: s.whole,
        };
        // Each scx segment's sources, repeated for each SolidCraft segment it became.
        let entries = |given: Option<&Vec<Vec<scx_planar::SegmentSource>>>, counts: &[usize]| -> Vec<Option<Vec<InputBoundary>>> {
            counts
                .iter()
                .enumerate()
                .flat_map(|(i, &n)| {
                    let known = given.and_then(|g| g.get(i)).filter(|s| !s.is_empty()).map(|s| {
                        let mut v: Vec<InputBoundary> = s.iter().map(source).collect();
                        v.sort();
                        v
                    });
                    std::iter::repeat_n(known, n)
                })
                .collect()
        };
        pieces
            .iter()
            .map(|p| {
                let (region, counts) = loose::region_from_counted(&p.region)?;
                let src = p.sources.as_ref();
                let outer = entries(src.map(|s| &s.outer), counts.first().map_or(&[][..], |c| &c[..]));
                let holes = counts.iter().skip(1).enumerate().map(|(h, c)| entries(src.and_then(|s| s.holes.get(h)), c)).collect();
                Ok(RegionWithHistory { region, outer, holes })
            })
            .collect()
    })
}

/// Where `p` lies against `region`, decided exactly by each loop's even–odd test; on a loop or
/// within rounding of it is the boundary (`scx_planar::Region::classify`).
pub fn region_place(region: &Region2, p: Vec2) -> Result<solidcraft_kernel_api::RegionPlace> {
    use solidcraft_kernel_api::RegionPlace;
    if !(p.x.is_finite() && p.y.is_finite()) {
        return Err(KernelError::Invalid("region place: a point that is not finite".into()));
    }
    let checked = loose::checked(region, scx_num::units::Resolution::default())?;
    let place = checked.classify(loose::p(p)).map_err(|e| KernelError::Failed(format!("region place: {e}")))?;
    Ok(match place {
        scx_planar::Place::Inside => RegionPlace::Inside,
        scx_planar::Place::Outside => RegionPlace::Outside,
        _ => RegionPlace::Boundary,
    })
}

/// A lower bound of how far `region`'s outer loop reaches from `from` along `along` (the least
/// of `(q - from)·along` over its points `q`); `None` where it is not bounded. From each
/// segment's greatest reach the other way (`scx_profile::Seg2::max_along`).
#[must_use]
pub fn region_reach_lower(region: &Region2, from: Vec2, along: solidcraft_kernel_api::PlaneDirection) -> Option<f64> {
    let d = match along {
        solidcraft_kernel_api::PlaneDirection::Plane(d) => d,
        solidcraft_kernel_api::PlaneDirection::Projected { x, y, onto } => {
            let dot = |a: [f64; 3]| a[0] * onto[0] + a[1] * onto[1] + a[2] * onto[2];
            Vec2::new(dot(x), dot(y))
        }
    };
    let len = d.len();
    if !(len.is_finite() && from.x.is_finite() && from.y.is_finite()) {
        return None;
    }
    if len == 0.0 {
        return Some(0.0);
    }
    let back = scx_num::vector2d::Vec2::new(-d.x / len, -d.y / len).normalized()?;
    let eps = 1e-9 * (1.0 + from.len());
    let mut most = f64::NEG_INFINITY;
    for s in &region.outer.segs {
        let s = loose::seg(s).ok()?;
        most = most.max(s.max_along(back, eps).ok()?);
    }
    // The least of q·d is -|d| max(q·(-d̂)); a bound `eps` under it.
    let lowest = -len * (most + eps) - from.dot(d);
    (most.is_finite() && lowest.is_finite()).then_some(lowest)
}

/// The scx plane of a sketch plane.
pub(crate) fn scx_plane(plane: &Plane) -> Result<scx_surface::Plane> {
    let p = |v: solidcraft_values::Vec3| scx_num::vector3d::Vec3::new(v.x, v.y, v.z);
    let n = plane.normal();
    let frame = scx_num::frame::Frame::new(scx_num::vector3d::Point3::new(plane.origin.x, plane.origin.y, plane.origin.z), p(n), p(plane.x))
        .ok_or_else(|| KernelError::Invalid("a plane that is not a frame".into()))?;
    Ok(scx_surface::Plane::new(frame))
}

/// Every planar face of `body` lying in `plane`, with its outward unit normal and its regions in
/// the plane's coordinates, in the body's face order (`scx_boolean::planar_faces_on`: a face
/// lies in the plane within `tolerance` mm or the body's resolution, whichever is larger, as the
/// pin reads it). A face with material on both sides or neither (a sheet's) has no outward side
/// and is left out.
pub fn planar_faces_on(body: &Body, plane: &Plane, tolerance: f64) -> Result<Vec<solidcraft_kernel_api::PlanarFaceOn>> {
    let tol = scx_num::units::Resolution::new(scx_num::units::Length::from_mm(tolerance))
        .ok_or_else(|| KernelError::Invalid(format!("planar faces on a plane: a tolerance of {tolerance} mm is not a length")))?;
    let brep = body.scx()?;
    let held = body.scx_held()?;
    let faces =
        scx_boolean::planar_faces_on(brep, &scx_plane(plane)?, tol).map_err(|e| KernelError::Failed(format!("planar faces on a plane: {e}")))?;
    let mut out = Vec::with_capacity(faces.len());
    for f in faces {
        let Some(outward) = f.outward else { continue };
        let face = held.ids().face_index(f.face).ok_or_else(|| KernelError::Internal("planar faces on a plane: a face not in the body".into()))?;
        out.push(solidcraft_kernel_api::PlanarFaceOn {
            face,
            outward: solidcraft_values::Vec3::new(outward.x, outward.y, outward.z),
            regions: vec![loose::region_from(&f.region)?],
        });
    }
    Ok(out)
}

/// The region of every planar face of `body` lying in `plane`, in the plane's coordinates and the
/// body's face order, a sheet's faces too ([`planar_faces_on`] leaves those out: they have no
/// outward side), to the body's own tolerance.
pub(crate) fn face_regions_on(body: &Body, plane: &Plane) -> Result<Vec<Region2>> {
    let tol = scx_num::units::Resolution::new(scx_num::units::Length::from_mm(body.tolerance()))
        .ok_or_else(|| KernelError::Internal("the regions of a body's flat faces: its tolerance is not a length".into()))?;
    let faces = scx_boolean::planar_faces_on(body.scx()?, &scx_plane(plane)?, tol)
        .map_err(|e| KernelError::Failed(format!("the regions of a body's flat faces: {e}")))?;
    faces.iter().map(|f| loose::region_from(&f.region)).collect()
}

/// `body`'s faces seen along `plane`'s normal: its planar faces parallel to the plane as regions
/// in the plane's coordinates ([`planar_faces_on`] at the face's level), each with its level and
/// whether it faces along the normal, and the counts of walls (planes square to the plane,
/// cylinders about its normal) and other faces, read to the body's own tolerance. A mesh body and
/// a body without edges are [`KernelError::Invalid`]. A NURBS or procedural extrusion along the
/// normal counts as another face here, not a wall (solidcore read those as walls too).
pub fn parallel_faces(body: &Body, plane: &Plane) -> Result<solidcraft_kernel_api::ParallelFaces> {
    let brep = body.scx().map_err(|_| KernelError::Invalid("parallel faces need an exact body".into()))?;
    if brep.edges().next().is_none() {
        return Err(KernelError::Invalid("parallel faces: a body without edges".into()));
    }
    let held = body.scx_held()?;
    let n = plane.normal();
    let dot = |v: &scx_num::vector3d::Vec3| v.x * n.x + v.y * n.y + v.z * n.z;
    let tolerance = body.tolerance();
    let mut out = solidcraft_kernel_api::ParallelFaces { tolerance, ..Default::default() };
    for face in brep.faces() {
        match face.surface() {
            scx_surface::Surface::Plane(p) => {
                let up = dot(&p.frame().z());
                if up.abs() >= 1.0 - 1e-9 {
                    let o = p.frame().origin();
                    let level = (solidcraft_values::Vec3::new(o.x, o.y, o.z) - plane.origin).dot(n);
                    let index =
                        held.ids().face_index(face.id()).ok_or_else(|| KernelError::Internal("parallel faces: a face not in the body".into()))?;
                    // The face's outward side, not its surface's normal (a boolean keeps a face on
                    // a surface facing the other way).
                    let on = planar_faces_on(body, &plane.offset(level), tolerance)?;
                    let read = on
                        .into_iter()
                        .find(|f| f.face == index)
                        .ok_or_else(|| KernelError::Failed("parallel faces: a face whose outward side is not known".into()))?;
                    out.faces.push(solidcraft_kernel_api::ParallelFace { regions: read.regions, level, up: read.outward.dot(n) > 0.0 });
                    continue;
                }
                if up.abs() <= 1e-9 {
                    out.walls += 1;
                    continue;
                }
            }
            scx_surface::Surface::Cylinder(c) if dot(&c.frame().z()).abs() >= 1.0 - 1e-9 => {
                out.walls += 1;
                continue;
            }
            _ => {}
        }
        out.other += 1;
    }
    Ok(out)
}

/// `body`'s section by `plane` as closed regions in the plane's coordinates
/// (`scx_boolean::plane_section_regions`, at the body's own resolution: `tolerance` is not used).
pub fn plane_section_regions(body: &Body, plane: &Plane, tolerance: f64) -> Result<Vec<Region2>> {
    let _ = tolerance;
    let brep = body.scx()?;
    let p = scx_plane(plane)?;
    let regions = crate::scx::with_cx(|cx| scx_boolean::plane_section_regions(brep, &p, cx)).map_err(|e| match e {
        // Said as a stop, which no caller keeps as the plane's answer.
        scx_boolean::BooleanError::Cancelled => KernelError::Stopped("plane section cancelled".into()),
        e => KernelError::Failed(format!("plane section: {e}")),
    })?;
    regions.iter().map(loose::region_from).collect()
}

/// [`plane_section_regions`], kept to what every one of `half_spaces` (a point of its plane and the
/// normal pointing away from what is kept, of any length) keeps, cut exactly in the plane. A strip
/// no deeper than `tolerance` (mm) counts neither as cut off nor as kept, so a half-space whose
/// plane is `plane` itself keeps the whole section.
pub fn plane_section_regions_within(
    body: &Body,
    plane: &Plane,
    half_spaces: &[(solidcraft_values::Vec3, solidcraft_values::Vec3)],
    tolerance: f64,
) -> Result<Vec<Region2>> {
    let unread = || KernelError::Invalid("plane section: a tolerance or a half-space that is not finite".into());
    if !tolerance.is_finite() {
        return Err(unread());
    }
    let regions = plane_section_regions(body, plane, tolerance)?;
    let reach = regions.iter().fold(solidcraft_geom::Aabb2::EMPTY, |all, r| all.union(&r.bounds()));
    match kept_in_plane(plane, &reach, half_spaces, tolerance).ok_or_else(unread)? {
        Kept::All => Ok(regions),
        Kept::Nothing => Ok(Vec::new()),
        Kept::Within(outline) => {
            let kept = Region2 { outer: solidcraft_values::Loop2::polygon(&outline), holes: Vec::new() };
            planar_regions_boolean(&regions, &[kept], BoolOp::Intersect, tolerance)
        }
    }
}

/// What half-spaces keep of a box in a plane ([`kept_in_plane`]).
enum Kept {
    All,
    Nothing,
    /// What lies in this polygon: convex, counter-clockwise, and past the box on the sides no
    /// half-space cuts.
    Within(Vec<Vec2>),
}

/// The part of `reach`, a box in `plane`'s coordinates, that every one of `half_spaces` keeps
/// ([`plane_section_regions_within`]); `None` for a half-space with a point that is not finite or
/// a normal without a direction.
fn kept_in_plane(
    plane: &Plane,
    reach: &solidcraft_geom::Aabb2,
    half_spaces: &[(solidcraft_values::Vec3, solidcraft_values::Vec3)],
    tolerance: f64,
) -> Option<Kept> {
    let corners = |b: &solidcraft_geom::Aabb2| [b.min, Vec2::new(b.max.x, b.min.y), b.max, Vec2::new(b.min.x, b.max.y)];
    let planes: Vec<_> =
        half_spaces.iter().map(|&(point, normal)| Some((point, normal.normalized().filter(|_| point.is_finite())?))).collect::<Option<_>>()?;
    if !(reach.min.x <= reach.max.x && reach.min.y <= reach.max.y) {
        return Some(Kept::All);
    }
    // Room round the box, so that no side of the outline runs along one of the box's.
    let mut outline = corners(&reach.inflated(reach.diagonal() + 1.0)).to_vec();
    let mut all = true;
    for (point, out) in planes {
        // How far past the half-space's plane a point of `plane` is: linear over it, so the box is
        // furthest out and furthest in at a corner.
        let past = |p: Vec2| (plane.to_world(p) - point).dot(out);
        let (least, most) = corners(reach).into_iter().map(past).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(h), hi.max(h)));
        if most <= tolerance {
            continue;
        }
        if least >= -tolerance {
            return Some(Kept::Nothing);
        }
        let mut cut = Vec::with_capacity(outline.len() + 1);
        for (&a, &b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
            let (ha, hb) = (past(a), past(b));
            if ha <= 0.0 {
                cut.push(a);
            }
            if (ha < 0.0 && hb > 0.0) || (ha > 0.0 && hb < 0.0) {
                cut.push(a + (b - a) * (ha / (ha - hb)));
            }
        }
        if cut.len() < 3 {
            return Some(Kept::Nothing);
        }
        outline = cut;
        all = false;
    }
    Some(if all { Kept::All } else { Kept::Within(outline) })
}

/// `body`'s section by `plane` ([`plane_section_regions`]), each region measured as the flat sheet
/// it is: its area, the length of its loops and its centroid with the error scx's integration on
/// its exact curves gives each (`scx_mass::mass`, `scx_mass::edge_length`) (main's #36406).
///
/// # Errors
/// A `tolerance` that is not above 0, a mesh body, and what [`plane_section_regions`] refuses.
pub fn section_measure(body: &Body, plane: &Plane, tolerance: f64) -> Result<Vec<solidcraft_kernel_api::SectionRegion>> {
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(KernelError::Invalid("measuring a section needs a tolerance above 0".into()));
    }
    if body.is_mesh() {
        return Err(KernelError::Invalid("measuring a section needs an exact body".into()));
    }
    plane_section_regions(body, plane, tolerance)?.iter().map(|region| region_measured(plane, region)).collect()
}

/// `region` of `plane` measured, for [`section_measure`].
fn region_measured(plane: &Plane, region: &Region2) -> Result<solidcraft_kernel_api::SectionRegion> {
    /// The relative accuracy each value is integrated to.
    const ACCURACY: f64 = 1e-12;
    /// The work of one region.
    const WORK: u64 = 50_000_000;
    let failed = |e: &dyn std::fmt::Display| KernelError::Failed(format!("section measure: {e}"));
    let sheet = crate::surfaces::patch_region(plane, region)?;
    let brep = sheet.scx()?;
    let accuracy = scx_mass::RelAccuracy::new(ACCURACY).map_err(|e| failed(&e))?;
    let stop = crate::scx::call_stop();
    let mut budget = scx_num::budget::Budget::new(WORK);
    let mass =
        scx_mass::mass(brep, &scx_mass::MassSpec::new(accuracy), &mut scx_brep::op::Scratch::new(), &mut budget, &stop).map_err(|e| failed(&e))?;
    let c = mass.area_centroid().ok_or_else(|| failed(&"a region with no area"))?;
    let (mut perimeter, mut perimeter_bound) = (0.0, 0.0);
    for edge in brep.edges() {
        let length = scx_mass::edge_length(edge, accuracy, &mut budget, &stop).map_err(|e| failed(&e))?;
        perimeter += length.value;
        perimeter_bound += length.error;
    }
    // The centroid is the first moment, taken from the reference point, over the area.
    let arm = (c - mass.about).length();
    let centroid_bound = (mass.error.area_first.length() + arm * mass.error.area) / mass.area;
    Ok(solidcraft_kernel_api::SectionRegion {
        area: mass.area,
        area_bound: mass.error.area,
        perimeter,
        perimeter_bound,
        centroid: solidcraft_values::Vec3::new(c.x, c.y, c.z),
        centroid_bound,
        holes: region.holes.len(),
    })
}

/// Whether `a` and `b` share area, by `eps`; `None` where that is not decided
/// (`scx_planar::regions_overlap`).
#[must_use]
pub fn regions_overlap(a: &Region2, b: &Region2, eps: f64) -> Option<bool> {
    let res = scx_num::units::Resolution::new(scx_num::units::Length::from_mm(eps))?;
    let (a, b) = (loose::checked(a, res).ok()?, loose::checked(b, res).ok()?);
    metered(|budget, stop| scx_planar::regions_overlap(&a, &b, res, budget, stop)).ok()
}

pub use scx_planar::fill::{Contour, FillFailure, FillNote, FillOptions, FillSide};

/// A channel filled by [`fill_channel`].
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelFill {
    /// The filled section: one counter-clockwise loop, no holes.
    pub region: Region2,
    /// How deep the channel reaches, measured as the depth is.
    pub channel_depth: f64,
    /// How deep it is filled.
    pub filled_depth: f64,
    /// Whether the channel is open on the far side.
    pub through: bool,
    /// What a caller may report.
    pub notes: Vec<FillNote>,
}

/// Why [`fill_channel`] refuses a fill, and the size that builds where there is one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillRefusal {
    /// Why.
    pub why: FillFailure,
    /// The nearest size that builds (a face's height or depth), where there is one.
    pub fit: Option<f64>,
}

/// Two walls cut back to the line touching both ([`bridge_walls`]).
#[derive(Clone, Debug, PartialEq)]
pub struct BridgedWalls {
    /// The left wall from its toe down to the root.
    pub left: Vec<Seg2>,
    /// The right wall from its toe down to the root.
    pub right: Vec<Seg2>,
    /// The toes, left then right.
    pub toes: [Vec2; 2],
    /// The touching line's unit normal, on the asked side.
    pub normal: Vec2,
    /// How far below the touching line the root lies.
    pub depth: f64,
}

fn chain(segs: &[Seg2]) -> Result<Vec<scx_profile::Seg2>> {
    segs.iter().map(loose::seg).collect()
}

fn chain_from(segs: &[scx_profile::Seg2]) -> Result<Vec<Seg2>> {
    segs.iter().map(loose::seg_from).collect()
}

/// The channel between two walls filled as `options` asks (`scx_planar::fill::fill`): each wall
/// a chain of lines and arcs in a plane's coordinates from its toe, the depth measured along
/// `depth_normal` (or from the chord between the toes). The inner `Err` is a fill the channel
/// cannot take, with the size that builds.
///
/// # Errors
/// [`KernelError::Invalid`] for walls, a normal, contours or a depth refused as input;
/// [`KernelError::Failed`] for other failures.
pub fn fill_channel(
    left: &[Seg2],
    right: &[Seg2],
    depth_normal: Option<Vec2>,
    options: &FillOptions,
) -> Result<std::result::Result<ChannelFill, FillRefusal>> {
    crate::guard("channel fill", || {
        let section = scx_planar::fill::Channel {
            left: chain(left)?,
            right: chain(right)?,
            depth_normal: depth_normal.map(|n| scx_num::vector2d::Vec2::new(n.x, n.y)),
        };
        match scx_planar::fill::fill(&section, options, scx_num::units::Resolution::default()) {
            Ok(f) => Ok(Ok(ChannelFill {
                region: loose::region_from(&f.region)?,
                channel_depth: f.channel_depth,
                filled_depth: f.filled_depth,
                through: f.through,
                notes: f.notes,
            })),
            Err(scx_planar::fill::FillError::Refused { why, fit }) => Ok(Err(FillRefusal { why, fit })),
            Err(e @ scx_planar::fill::FillError::Invalid(_)) => Err(KernelError::Invalid(format!("channel fill: {e}"))),
            Err(e) => Err(KernelError::Failed(format!("channel fill: {e}"))),
        }
    })
}

/// The depth margin the fill of the channel between `left` and `right` keeps from what a face
/// touches (`scx_planar::fill::margin`): for a caller that compares walls against the fill's
/// own margin rather than computing it again.
///
/// # Errors
/// [`KernelError::Invalid`] for walls that are not profile segments.
pub fn fill_margin(left: &[Seg2], right: &[Seg2]) -> Result<f64> {
    let section = scx_planar::fill::Channel { left: chain(left)?, right: chain(right)?, depth_normal: None };
    Ok(scx_planar::fill::margin(&section, scx_num::units::Resolution::default()))
}

/// `left` and `right` (each one line or one arc, in a plane's coordinates) cut back to the line
/// touching both from `up`'s side, the face `below` that line (`scx_planar::bridge::bridge`):
/// each wall from where the line touches it (its toe) down to where the walls meet or come
/// nearest, ready for [`fill_channel`]. The inner `Err` is a pair refused with a reason
/// ([`FillFailure::NoTouchingLine`], [`FillFailure::FaceBelowRoot`] with the depth that builds).
///
/// # Errors
/// [`KernelError::Invalid`] for walls, a side or a depth refused as input.
pub fn bridge_walls(left: &Seg2, right: &Seg2, up: Vec2, below: f64) -> Result<std::result::Result<BridgedWalls, FillRefusal>> {
    crate::guard("bridge walls", || {
        let made = scx_planar::bridge::bridge(
            &loose::seg(left)?,
            &loose::seg(right)?,
            scx_num::vector2d::Vec2::new(up.x, up.y),
            below,
            scx_num::units::Resolution::default(),
        );
        match made {
            Ok(b) => Ok(Ok(BridgedWalls {
                left: chain_from(&b.left)?,
                right: chain_from(&b.right)?,
                toes: b.toes.map(loose::v),
                normal: Vec2::new(b.normal.x, b.normal.y),
                depth: b.depth,
            })),
            Err(scx_planar::bridge::BridgeError::Refused { why, fit }) => Ok(Err(FillRefusal { why, fit })),
            Err(e) => Err(KernelError::Invalid(format!("bridge walls: {e}"))),
        }
    })
}

/// Each loop closed within ten times `tol` and within the segment budget, each segment finite
/// and of some length (a line's ends apart, an arc of a positive radius turning at most once).
fn check_regions<'a>(regions: impl Iterator<Item = &'a Region2>, tol: f64) -> Result<()> {
    let mut edges = 0usize;
    for lp in regions.flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)) {
        edges = edges.saturating_add(lp.segs.len());
        if edges > MAX_PLANAR_SEGMENTS || lp.segs.is_empty() || !lp.is_closed(tol * 10.0) {
            return Err(KernelError::Invalid("planar boolean needs closed loops within its geometry budget".into()));
        }
        let finite = |p: Vec2| p.x.is_finite() && p.y.is_finite() && p.x.abs() < 1e9 && p.y.abs() < 1e9;
        for s in &lp.segs {
            let valid = match *s {
                Seg2::Line { a, b } => finite(a) && finite(b) && a.dist(b) > 1e-12,
                Seg2::Arc { center, radius, start, sweep } => {
                    finite(center)
                        && radius.is_finite()
                        && radius > 0.0
                        && radius < 1e9
                        && start.is_finite()
                        && sweep.is_finite()
                        && sweep.abs() > 1e-12
                        && sweep.abs() <= std::f64::consts::TAU + 1e-9
                }
                Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].into_iter().all(finite) && p0.dist(p3) > 1e-12,
                Seg2::Conic { a, apex, b, w } => [a, apex, b].into_iter().all(finite) && w.is_finite() && w > 1e-9 && a.dist(b) > 1e-12,
                Seg2::Bezier { n, ref p } => {
                    p.get(..=usize::from(n)).is_some_and(|p| p.iter().copied().all(finite)) && s.start().dist(s.end()) > 1e-12
                }
            };
            if !valid {
                let what = if s.is_line_or_arc() { "lines and circular arcs" } else { "free-form segments" };
                return Err(KernelError::Invalid(format!("planar boolean supports finite nondegenerate {what}")));
            }
        }
    }
    Ok(())
}

/// Extrude normalized planar material as one logical compound, retaining every disjoint
/// region and its holes. The regions are united in the plane first (overlapping ones merge;
/// `scx_planar::boolean_chorded`), and pieces of the union that touch each other are refused:
/// apart, each is extruded on its own and the solids joined as one body.
pub fn extrude_planar_regions(plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<Body> {
    crate::guard("planar material extrusion", || {
        check_regions(regions.iter(), 1e-7)?;
        if regions.is_empty() {
            return Err(KernelError::Invalid("empty planar material extrusion".into()));
        }
        let united = match planar_regions_boolean(regions, &[], BoolOp::Union, 1e-7) {
            Ok(u) => u,
            Err(KernelError::Invalid(m)) if m.contains("touches itself") => {
                return Err(KernelError::Invalid("planar material pieces touch at a boundary".into()));
            }
            Err(e) => return Err(e),
        };
        if united.is_empty() {
            return Err(KernelError::Invalid("empty planar material extrusion".into()));
        }
        let pieces = crate::extrude(plane, &united, start, end)?;
        crate::ops::join_pieces(pieces)?.ok_or_else(|| KernelError::Failed("empty planar material extrusion".into()))
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod planar_tests {
    use super::*;
    use solidcraft_math::det::DetMath;
    use solidcraft_values::Loop2;
    #[test]
    fn single_prism_intersection_uses_common_height_in_both_orders() {
        for k in [1.0, 0.05] {
            for (lo, height, expected) in [
                (7.5, 10.0, Some((7.5, 17.5))),
                (15.0, 10.0, Some((15.0, 22.5))),
                (-5.0, 15.0, Some((5.0, 10.0))),
                (22.5, 10.0, None),
                (25.0, 10.0, None),
            ] {
                let a = crate::cylinder(solidcraft_values::Vec3::new(12.5, 5.0, 5.0) * k, solidcraft_values::Vec3::Z, 2.5 * k, 17.5 * k).unwrap();
                let b = crate::box_solid(solidcraft_values::Vec3::new(10.0, 5.0, lo) * k, solidcraft_values::Vec3::new(22.5, 10.0, lo + height) * k)
                    .unwrap();
                for (lhs, rhs) in [(&a, &b), (&b, &a)] {
                    let result = crate::boolean(lhs, rhs, BoolOp::Intersect).unwrap();
                    if let Some((bottom, top)) = expected {
                        let body = result.expect("a positive-height half disc is a solid");
                        assert!(body.validity().is_empty());
                        assert!(body.history().is_some(), "clipped caps and walls retain their operand history");
                        let expected = std::f64::consts::PI * (2.5 * k).det_powi(2) * (top - bottom) * k / 2.0;
                        let actual = crate::measure(&body).unwrap().volume;
                        assert!((actual - expected).abs() < expected * 2e-3, "{lo} {height} {k}: {actual} != {expected}");
                        let bounds = body.mesh(&crate::MeshTolerance::chord(k * 1e-3)).unwrap().bounds();
                        assert!((bounds.min.z - bottom * k).abs() < k * 1e-7);
                        assert!((bounds.max.z - top * k).abs() < k * 1e-7);
                    } else {
                        assert!(result.is_none(), "touching or separated caps have no intersection volume");
                    }
                }
            }
        }
    }
    #[test]
    fn shared_arc_line_endpoint_roundoff_does_not_open_a_union() {
        let a = Region2 { outer: Loop2::polygon(&[Vec2::new(-2., 0.), Vec2::new(2., 0.), Vec2::new(2., 2.), Vec2::new(-2., 2.)]), holes: vec![] };
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        for epsilon in [-4e-14, 4e-14] {
            let b = Region2 {
                outer: Loop2 {
                    segs: vec![
                        line((1.15, epsilon), (-1.15, -epsilon)),
                        Seg2::Arc { center: Vec2::new(-1.35, epsilon), radius: 0.2, start: 0., sweep: -std::f64::consts::FRAC_PI_2 },
                        line((-1.35, -0.2), (-2.4, -0.2)),
                        line((-2.4, -0.2), (-2.4, -1.)),
                        line((-2.4, -1.), (2.4, -1.)),
                        line((2.4, -1.), (2.4, -0.2)),
                        line((2.4, -0.2), (1.35, -0.2)),
                        Seg2::Arc {
                            center: Vec2::new(1.35, -epsilon),
                            radius: 0.2,
                            start: -std::f64::consts::FRAC_PI_2,
                            sweep: -std::f64::consts::FRAC_PI_2,
                        },
                    ],
                },
                holes: vec![],
            };
            let result = planar_regions_boolean(std::slice::from_ref(&a), std::slice::from_ref(&b), BoolOp::Union, 1e-5).unwrap();
            assert_eq!(result.len(), 1);
            assert!(result[0].outer.is_closed(1e-4));
            assert!((result[0].area() - a.area() - b.area()).abs() < 1e-6);
        }
    }
    #[test]
    fn a_ledge_shorter_than_the_record_tolerance_reads_back_as_one_region() {
        // A plate with a ledge 0.0001 tall along part of its lower edge: the record holds a
        // tolerance of 2e-5 mm, so the ledge's short side has both ends within ten times that.
        // Read back, its outline is one loop of six lines, not split into a loop of one line.
        let ledged = Region2 {
            outer: Loop2::polygon(
                &[(100.0, 3.0), (100.0, 3.0001), (97.0, 3.0001), (97.0, 60.0), (0.0, 60.0), (0.0, 3.0)].map(|(x, y)| Vec2::new(x, y)),
            ),
            holes: vec![],
        };
        let below = rectangle(Vec2::new(0.0, -12.0), Vec2::new(100.0, 0.0));
        let out = planar_regions_boolean(std::slice::from_ref(&ledged), std::slice::from_ref(&below), BoolOp::Union, 1e-7).unwrap();
        assert_eq!(out.len(), 2, "{out:?}");
        let top = out.iter().find(|r| r.outer.contains(Vec2::new(50.0, 30.0))).unwrap();
        assert!(top.outer.segs.len() == 6 && top.outer.is_closed(1e-9), "{top:?}");
        assert!((top.area() - ledged.area()).abs() < 1e-9, "{}", top.area());
    }
    fn rectangle(a: Vec2, b: Vec2) -> Region2 {
        Region2 { outer: Loop2::polygon(&[a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)]), holes: vec![] }
    }
    #[test]
    fn compound_planar_extrusion_normalizes_overlap_and_retains_islands() {
        let plane = Plane::named("XY").unwrap();
        let a = rectangle(Vec2::ZERO, Vec2::new(10.0, 10.0));
        let b = rectangle(Vec2::new(5.0, 0.0), Vec2::new(15.0, 10.0));
        let body = extrude_planar_regions(&plane, &[a.clone(), b], 0.0, 2.0).unwrap();
        assert!((crate::measure(&body).unwrap().volume - 300.0).abs() < 1e-6);
        let inner = Region2 { outer: Loop2::circle(Vec2::new(5.0, 5.0), 2.0), holes: vec![] };
        let body = extrude_planar_regions(&plane, &[a.clone(), inner.clone()], 0.0, 2.0).unwrap();
        assert!((crate::measure(&body).unwrap().volume - 200.0).abs() < 1e-6);
        let annulus = Region2 { outer: a.outer, holes: vec![Loop2::circle(Vec2::new(5.0, 5.0), 3.0)] };
        let body = extrude_planar_regions(&plane, &[annulus, inner], 0.0, 2.0).unwrap();
        let expected = (100.0 - std::f64::consts::PI * 5.0) * 2.0;
        assert!((crate::measure(&body).unwrap().volume - expected).abs() < 0.1);
        assert_eq!(body.shell_count(), 2);
        // Two squares meeting at a corner: scx holds the two prisms, touching along an edge, as
        // one body of two shells (solidcore refused it).
        let a = rectangle(Vec2::ZERO, Vec2::new(10.0, 10.0));
        let b = rectangle(Vec2::new(10.0, 10.0), Vec2::new(20.0, 20.0));
        let touching = extrude_planar_regions(&plane, &[a, b], 0.0, 2.0).unwrap();
        assert!(touching.validity().is_empty() && touching.shell_count() == 2, "{:?}", touching.validity());
        assert!((crate::measure(&touching).unwrap().volume - 400.0).abs() < 1e-6);
        let circles = [Vec2::ZERO, Vec2::new(10.0, 0.0)].map(|center| Region2 { outer: Loop2::circle(center, 5.0), holes: vec![] });
        assert!(extrude_planar_regions(&plane, &circles, 0.0, 2.0).is_err());
    }
    /// An ellipse about `c` with semi-axes `a` (along x) and `b`, as four exact conics.
    fn ellipse(c: Vec2, a: f64, b: f64) -> Loop2 {
        let corners = [c + Vec2::new(a, 0.0), c + Vec2::new(0.0, b), c - Vec2::new(a, 0.0), c - Vec2::new(0.0, b)];
        let w = std::f64::consts::FRAC_1_SQRT_2;
        Loop2 {
            segs: (0..4).map(|i| Seg2::Conic { a: corners[i], apex: corners[i] + corners[(i + 1) % 4] - c, b: corners[(i + 1) % 4], w }).collect(),
        }
    }
    /// The same conic to rounding: scx's planar boolean hands its arcs back recomputed, a few
    /// ulps off the ones drawn.
    fn same_conic(a: &Seg2, b: &Seg2) -> bool {
        let near = |p: Vec2, q: Vec2| (p - q).len() <= 1e-9;
        match (a, b) {
            (Seg2::Conic { a: a0, apex: m0, b: b0, w: w0 }, Seg2::Conic { a: a1, apex: m1, b: b1, w: w1 }) => {
                near(*a0, *a1) && near(*m0, *m1) && near(*b0, *b1) && (w0 - w1).abs() <= 1e-12
            }
            _ => a == b,
        }
    }
    /// Whether `s` is a conic every point of which lies on the ellipse about `c` with semi-axes
    /// `a` (along x) and `b`.
    fn on_ellipse(s: &Seg2, c: Vec2, a: f64, b: f64) -> bool {
        let Seg2::Conic { a: p0, apex, b: p2, w } = *s else { return false };
        (0..=16).all(|k| {
            let t = f64::from(k) / 16.0;
            let (u0, u1, u2) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * w, t * t);
            let p = (p0 * u0 + apex * u1 + p2 * u2) * (1.0 / (u0 + u1 + u2));
            let (x, y) = ((p.x - c.x) / a, (p.y - c.y) / b);
            (x * x + y * y - 1.0).abs() < 1e-12
        })
    }
    #[test]
    fn free_form_cut_outs_stay_exact_whole_or_cut() {
        let plate = rectangle(Vec2::ZERO, Vec2::new(100.0, 60.0));
        let hole = Region2 { outer: ellipse(Vec2::new(40.0, 30.0), 15.0, 8.0), holes: vec![] };
        let out = planar_regions_boolean(std::slice::from_ref(&plate), std::slice::from_ref(&hole), BoolOp::Cut, 1e-7).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].holes.len(), 1);
        // The whole ellipse comes back as its four exact conics, running as a hole (clockwise):
        // the plate less π·15·8.
        let h = &out[0].holes[0];
        assert_eq!(h.segs.len(), 4);
        assert!(h.segs.iter().all(|s| hole.outer.segs.iter().any(|t| same_conic(t, &s.reversed()))), "{h:?}");
        assert!(h.signed_area() < 0.0);
        let exact = 6000.0 - std::f64::consts::PI * 15.0 * 8.0;
        assert!((out[0].area() - exact).abs() < 1e-9, "{} vs {exact}", out[0].area());
        // What the cut takes is the ellipse, whole and exact, counter-clockwise.
        let taken = planar_regions_boolean(std::slice::from_ref(&plate), std::slice::from_ref(&hole), BoolOp::Intersect, 1e-7).unwrap();
        // scx hands it back as conics of that ellipse, though not always at the drawn quarters.
        assert!(taken.len() == 1 && taken[0].outer.segs.iter().all(|s| on_ellipse(s, Vec2::new(40.0, 30.0), 15.0, 8.0)), "{taken:?}");
        assert!((taken[0].outer.signed_area() - std::f64::consts::PI * 15.0 * 8.0).abs() < 1e-9, "{taken:?}");
        // An ellipse centred on the plate's edge makes a notch of half the ellipse: its part
        // inside is the ellipse's own conics, cut where they cross the edge, so the notch takes
        // exactly half the ellipse.
        let over = Region2 { outer: ellipse(Vec2::new(100.0, 30.0), 15.0, 8.0), holes: vec![] };
        let out = planar_regions_boolean(std::slice::from_ref(&plate), std::slice::from_ref(&over), BoolOp::Cut, 1e-7).unwrap();
        assert_eq!(out.len(), 1);
        assert!(out[0].holes.is_empty() && !out[0].outer.is_line_arc());
        let notched = 6000.0 - std::f64::consts::PI * 15.0 * 8.0 / 2.0;
        assert!((out[0].area() - notched).abs() < 1e-6, "{} vs {notched}", out[0].area());
        // Two ellipses that overlap join into one outline of their conics; apart, both stay whole.
        let beside = |dx: f64| Region2 { outer: ellipse(Vec2::new(40.0 + dx, 30.0), 15.0, 8.0), holes: vec![] };
        let joined = planar_regions_boolean(std::slice::from_ref(&hole), &[beside(20.0)], BoolOp::Union, 1e-7).unwrap();
        assert!(joined.len() == 1 && joined[0].outer.segs.iter().all(|s| !s.is_line_or_arc()), "{joined:?}");
        let apart = planar_regions_boolean(std::slice::from_ref(&hole), &[beside(40.0)], BoolOp::Union, 1e-7).unwrap();
        // Each stays its own whole ellipse, as conics of it (scx may divide it otherwise than drawn).
        assert!(apart.len() == 2, "{apart:?}");
        for r in &apart {
            let c = if r.outer.contains(Vec2::new(40.0, 30.0)) { Vec2::new(40.0, 30.0) } else { Vec2::new(80.0, 30.0) };
            assert!(r.outer.segs.iter().all(|s| on_ellipse(s, c, 15.0, 8.0)), "{apart:?}");
            assert!((r.outer.signed_area() - std::f64::consts::PI * 15.0 * 8.0).abs() < 1e-9, "{apart:?}");
        }
        // The flat material extrudes with the exact elliptic wall: four conic faces, two caps.
        let body = extrude_planar_regions(&Plane::XY, &planar_regions_boolean(&[plate], &[hole], BoolOp::Cut, 1e-7).unwrap(), 0.0, 2.0).unwrap();
        assert_eq!(body.face_count(), 4 + 4 + 2);
        let v = crate::measure(&body).unwrap().volume;
        assert!((v - exact * 2.0).abs() < 1e-3 * exact, "{v}");
    }
    #[test]
    fn free_form_loops_that_are_not_finite_are_refused() {
        let plate = rectangle(Vec2::ZERO, Vec2::new(100.0, 60.0));
        let mut bad = ellipse(Vec2::new(40.0, 30.0), 15.0, 8.0);
        bad.segs[1] = Seg2::Conic { a: bad.segs[1].start(), apex: Vec2::new(f64::NAN, 0.0), b: bad.segs[1].end(), w: 1.0 };
        let e = planar_regions_boolean(std::slice::from_ref(&plate), &[Region2 { outer: bad, holes: vec![] }], BoolOp::Cut, 1e-7).unwrap_err();
        assert!(e.to_string().contains("free-form"), "{e}");
    }
    #[test]
    fn many_small_cut_outs_far_apart_cut_as_before() {
        // 400 round holes in a strip: almost every pair of segments is far apart.
        let plate = rectangle(Vec2::ZERO, Vec2::new(2000.0, 20.0));
        let holes: Vec<Region2> =
            (0..400).map(|i| Region2 { outer: Loop2::circle(Vec2::new(2.5 + 5.0 * i as f64, 10.0), 1.8), holes: vec![] }).collect();
        let out = planar_regions_boolean(&[plate], &holes, BoolOp::Cut, 1e-7).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].holes.len(), 400);
        let exact = 40_000.0 - 400.0 * std::f64::consts::PI * 1.8 * 1.8;
        assert!((out[0].area() - exact).abs() < 1e-6, "{}", out[0].area());
    }
    /// Loops are closed only within the chaining tolerance. A ray level with one end of such a
    /// gap slipped through it without a crossing, so a point beside the loop counted as inside:
    /// a sheet shrunk by a parameter change (sketch solver residuals of 1e-13 mm) lost a bend
    /// zone that way and its unfold failed.
    #[test]
    fn ray_parity_closes_the_gaps_chaining_leaves() {
        let gap = 1e-13;
        let square = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
                Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
                Seg2::Line { a: Vec2::new(10.0, 10.0), b: Vec2::new(0.0, 10.0) },
                Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(0.0, 5.0 + gap) },
                Seg2::Line { a: Vec2::new(0.0, 5.0), b: Vec2::new(0.0, 0.0) },
            ],
        };
        // A neighbour with an edge level with the gap joins the square instead of being
        // dropped as if it lay inside it (which left the outline open: no result at all).
        let a = Region2 { outer: square, holes: vec![] };
        let b = rectangle(Vec2::new(-4.0, 2.0), Vec2::new(0.0, 5.0));
        let union = planar_regions_boolean(&[a], &[b], BoolOp::Union, 1e-7).unwrap();
        assert_eq!(union.len(), 1);
        assert!((union[0].area().abs() - 112.0).abs() < 1e-9, "{}", union[0].area());
    }
    /// Two edges lying on one another within the tolerance, a hair from parallel, meet at a
    /// point somewhere along their overlap. Taken for a crossing, that point split the square's
    /// edge once more: 5e-8 mm before its end, which left an edge shorter than the tolerance in
    /// the result, or in the middle of a straight edge. Edges on one line within the tolerance
    /// are one edge of the result: where they meet is no corner.
    #[test]
    fn overlapping_lines_a_hair_from_parallel_do_not_cross() {
        let square = rectangle(Vec2::ZERO, Vec2::new(10.0, 10.0));
        // A quadrilateral from x = 4 to x = 14 with one edge along the square's bottom edge,
        // tilted by 1e-9 rad about (meet, 0), and the opposite edge at y = far.
        let quad = |meet: f64, far: f64| {
            let on = |x: f64| Vec2::new(x, (meet - x) * 1e-9);
            let mut corners = [on(4.0), on(14.0), Vec2::new(14.0, far), Vec2::new(4.0, far)];
            if far < 0.0 {
                corners.reverse();
            }
            Region2 { outer: Loop2::polygon(&corners), holes: vec![] }
        };
        let lengths = |r: &Region2| {
            let mut all: Vec<f64> = r.outer.segs.iter().map(Seg2::length).collect();
            all.sort_by(f64::total_cmp);
            all
        };
        let same = |got: &[f64], want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6);
        for meet in [10.0 - 5e-8, 7.0] {
            // Below the square, against its bottom edge: cut away, it leaves the square, its four
            // edges whole (the quadrilateral's corner at x = 4 lies within 1e-8 of the bottom
            // edge, on its line, and its edge from there is no more than 1e-8 off it).
            let below = quad(meet, -5.0);
            let cut = planar_regions_boolean(std::slice::from_ref(&square), std::slice::from_ref(&below), BoolOp::Cut, 1e-7).unwrap();
            assert_eq!(cut.len(), 1, "{meet}");
            assert!(same(&lengths(&cut[0]), &[10.0, 10.0, 10.0, 10.0]), "{meet}: cut edges {:?}", lengths(&cut[0]));
            assert!((cut[0].area() - 100.0).abs() < 1e-6, "{meet}: {}", cut[0].area());
            // Over the square, flush with that edge and reaching past it to x = 14: the
            // union's outline runs along y = 0 once, one edge from 0 to 14 (the quadrilateral's
            // bottom edge lies within 1e-8 of the line y = 0 all along).
            let flush = quad(meet, 5.0);
            let union = planar_regions_boolean(std::slice::from_ref(&square), std::slice::from_ref(&flush), BoolOp::Union, 1e-7)
                .unwrap_or_else(|e| panic!("{meet}: union {e}"));
            assert_eq!(union.len(), 1, "{meet}");
            assert!(same(&lengths(&union[0]), &[4.0, 5.0, 5.0, 10.0, 10.0, 14.0]), "{meet}: union edges {:?}", lengths(&union[0]));
            assert!((union[0].area() - 120.0).abs() < 1e-6, "{meet}: {}", union[0].area());
        }
    }
    #[test]
    fn tiny_tool_between_circle_and_display_chord_is_not_lost() {
        let circle = Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![] };
        let sampled = circle.outer.polyline(1e-3);
        let direction = (sampled[0] + sampled[1]).normalized().unwrap();
        let at = direction * 9.9998;
        let half = Vec2::new(0.000025, 0.000025);
        let square = rectangle(at - half, at + half);
        assert!(square.outer.segs.iter().all(|s| s.start().len() < 10.0));
        assert!(!circle.contains(at), "fixture must lie outside the display chord");
        let cut = planar_regions_boolean(std::slice::from_ref(&circle), std::slice::from_ref(&square), BoolOp::Cut, 1e-7).unwrap();
        assert_eq!(cut.len(), 1);
        assert_eq!(cut[0].holes.len(), 1);
        assert!((cut[0].holes[0].signed_area().abs() - 2.5e-9).abs() < 1e-13);
        let intersect = planar_regions_boolean(&[circle], &[square], BoolOp::Intersect, 1e-7).unwrap();
        assert_eq!(intersect.len(), 1);
        assert!((intersect[0].area() - 2.5e-9).abs() < 1e-13);
    }
    /// A 200 x 37 plate turned by `theta` about the origin, and the fillet region of one of its
    /// corners: an arc of radius `r` tangent to both edges there, closed by two lines that meet
    /// `reach` out past the corner.
    fn plate_and_corner_fillet(theta: f64, r: f64, reach: f64) -> (Region2, Region2) {
        let (sn, cs) = theta.det_sin_cos();
        let rot = |x: f64, y: f64| Vec2::new(x * cs - y * sn, x * sn + y * cs);
        let (w, lo, hi) = (200.0, -40.25, -3.25);
        let plate = Region2 { outer: Loop2::polygon(&[rot(0.0, hi), rot(0.0, lo), rot(w, lo), rot(w, hi)]), holes: vec![] };
        let arc = Seg2::Arc { center: rot(w - r, lo + r), radius: r, start: theta, sweep: -std::f64::consts::FRAC_PI_2 };
        let out = rot(w + reach, lo - reach);
        let cut =
            Region2 { outer: Loop2 { segs: vec![arc, Seg2::Line { a: arc.end(), b: out }, Seg2::Line { a: out, b: arc.start() }] }, holes: vec![] };
        (plate, cut)
    }
    /// A contact between a line and an arc that touch is one point. The quadratic's two roots
    /// there are rounding noise: a 1e-12 mm error in the centre's distance from the line moves
    /// them 2e-6 mm either way along it, and the cut then ran that far along the plate's edge
    /// past the arc's end before turning onto the arc: an edge a few millionths of a millimetre
    /// long in the result. Which turns of the plate do that is a matter of rounding, so every
    /// one is tried.
    #[test]
    fn an_arc_tangent_to_the_edges_it_ends_on_leaves_no_hairline_edges() {
        for k in 0..=360 {
            let theta = (k as f64 * 0.25).to_radians();
            for r in [2.0, 0.5, 25.0] {
                let (plate, cut) = plate_and_corner_fillet(theta, r, 0.4);
                let out = planar_regions_boolean(std::slice::from_ref(&plate), std::slice::from_ref(&cut), BoolOp::Cut, 1e-7)
                    .unwrap_or_else(|e| panic!("{k} r {r}: {e}"));
                assert_eq!(out.len(), 1, "{k} r {r}");
                let lp = &out[0].outer;
                let shortest = lp.segs.iter().map(Seg2::length).fold(f64::MAX, f64::min);
                let arcs = lp.segs.iter().filter(|s| matches!(s, Seg2::Arc { .. })).count();
                assert!(
                    out[0].holes.is_empty() && lp.segs.len() == 5 && arcs == 1 && shortest > 0.5,
                    "{k} r {r}: {} edges, shortest {shortest:e}",
                    lp.segs.len()
                );
                let want = 200.0 * 37.0 - r * r * (1.0 - std::f64::consts::FRAC_PI_4);
                assert!((out[0].area() - want).abs() < 1e-9, "{k} r {r}: {} vs {want}", out[0].area());
                // What the cut takes is the corner's fillet region, whole.
                let taken = planar_regions_boolean(std::slice::from_ref(&plate), std::slice::from_ref(&cut), BoolOp::Intersect, 1e-7).unwrap();
                assert!(taken.len() == 1 && taken[0].outer.segs.len() == 3, "{k} r {r}: {taken:?}");
                assert!((taken[0].area() - r * r * (1.0 - std::f64::consts::FRAC_PI_4)).abs() < 1e-9, "{k} r {r}");
            }
        }
    }
    /// A 55 x 30 plate whose bottom edge bends up by `slope` over its last 5 mm before the
    /// corner at (100, 50), and a strip 3 wide below the straight 50 mm, as a sheet's bend zone
    /// lies against its base: the strip's corners on that edge rounded to the nanometre, as a
    /// flange keeps them, and moved by `off`. Both turned by `theta` about the origin.
    fn plate_and_strip_by_a_bent_edge(theta: f64, slope: f64, off: Vec2) -> (Region2, Region2) {
        let (sn, cs) = theta.det_sin_cos();
        let rot = |x: f64, y: f64| Vec2::new(x * cs - y * sn, x * sn + y * cs);
        let nm = |p: Vec2| Vec2::new((p.x * 1e9).round() / 1e9, (p.y * 1e9).round() / 1e9) + off;
        let plate = [rot(95.0, 50.0 + 5.0 * slope), rot(100.0, 50.0), rot(150.0, 50.0), rot(150.0, 80.0), rot(95.0, 80.0)];
        let strip = [nm(rot(100.0, 50.0)), rot(100.0, 47.0), rot(150.0, 47.0), nm(rot(150.0, 50.0))];
        (Region2 { outer: Loop2::polygon(&plate), holes: vec![] }, Region2 { outer: Loop2::polygon(&strip), holes: vec![] })
    }
    /// The bent piece of the plate's edge, a hair from the strip's edge, crosses it short of
    /// the corner they share: the corners a nanometre apart at most, the crossing up to a
    /// hundred times that before it at a slope of 1 in 100, a thousand at 1 in 1000. A split
    /// there left a sliver of edge shorter than the distance within which the loops join their
    /// pieces; the chaining took it for a second way out of the corner, and a loop of that one
    /// sliver is open, its area not zero away from the origin: a hole no outline held (no
    /// result at all) or a region of its own. The union is the plate and the strip, whole: six
    /// edges, the strip's end and the plate's on the line x = 150 one edge from y = 47 to 80.
    #[test]
    fn a_bent_edge_crossing_its_neighbour_by_their_corner_leaves_no_sliver() {
        let union_is_whole = |(plate, strip): (Region2, Region2), what: &str| {
            let want = plate.area() + strip.area();
            for (a, b) in [(&plate, &strip), (&strip, &plate)] {
                let out = planar_regions_boolean(std::slice::from_ref(a), std::slice::from_ref(b), BoolOp::Union, 1e-7)
                    .unwrap_or_else(|e| panic!("{what}: {e}"));
                assert_eq!(out.len(), 1, "{what}: {out:?}");
                let lp = &out[0].outer;
                let shortest = lp.segs.iter().map(Seg2::length).fold(f64::MAX, f64::min);
                assert!(out[0].holes.is_empty() && lp.segs.len() == 6 && shortest > 2.9, "{what}: {} edges, shortest {shortest:e}", lp.segs.len());
                assert!((out[0].area() - want).abs() < 1e-6, "{what}: {} vs {want}", out[0].area());
            }
        };
        for k in 0..360 {
            for slope in [0.01, 0.001] {
                union_is_whole(plate_and_strip_by_a_bent_edge((k as f64 * 0.25).to_radians(), slope, Vec2::ZERO), &format!("{k} slope {slope}"));
            }
        }
        // Corners a few nanometres apart, any way round: the sliver is then longer than the
        // tolerance (1e-7 with the strip 1e-9 into the plate) but shorter than the joining
        // distance (1e-6).
        for k in 0..16 {
            for d in [1e-9, 4e-9] {
                let off = Vec2::from_angle(k as f64 * std::f64::consts::TAU / 16.0) * d;
                union_is_whole(plate_and_strip_by_a_bent_edge(0.0, 0.01, off), &format!("off {off:?}"));
            }
        }
    }
    #[test]
    fn planar_region_api_rejects_hostile_values_and_budgets() {
        let plate = rectangle(Vec2::ZERO, Vec2::new(10.0, 10.0));
        for tolerance in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
            assert!(planar_regions_boolean(std::slice::from_ref(&plate), &[], BoolOp::Union, tolerance).is_err());
        }
        let mut bad = plate.clone();
        bad.outer.segs[0] = Seg2::Line { a: Vec2::new(f64::NAN, 0.0), b: Vec2::X };
        assert!(planar_regions_boolean(&[bad], &[], BoolOp::Union, 1e-7).is_err());
        let many = vec![plate; MAX_PLANAR_SEGMENTS / 4 + 1];
        assert!(planar_regions_boolean(&many, &[], BoolOp::Union, 1e-7).is_err());
    }
}

#[cfg(test)]
mod section_measure_tests {
    use super::*;
    use crate::{box_solid, cylinder};
    use solidcraft_math::det::DetMath as _;
    use solidcraft_values::Vec3;
    use std::f64::consts::{FRAC_1_SQRT_2, PI};

    /// #34014: the section of a 60 x 40 x 25 block with a radius 8 hole along Z at (20, 15), by
    /// z = 10, is 2400 - 64π in area and 200 + 16π round, with one hole; its centroid is the
    /// block's less the hole's moment, ((2400·30 - 64π·20) / A, (2400·20 - 64π·15) / A, 10).
    #[test]
    fn a_section_of_a_drilled_block_is_measured_exactly() {
        let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 25.0)).unwrap();
        let drill = cylinder(Vec3::new(20.0, 15.0, -5.0), Vec3::Z, 8.0, 40.0).unwrap();
        let body = crate::boolean(&block, &drill, BoolOp::Cut).unwrap().unwrap();
        let at = |z: f64| Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY };
        let cut = section_measure(&body, &at(10.0), 1e-6).unwrap();
        assert_eq!((cut.len(), cut[0].holes), (1, 1));
        let hole = 64.0 * PI;
        let area = 2400.0 - hole;
        assert!((cut[0].area - area).abs() < 1e-9 && cut[0].area_bound < 1e-6, "{cut:?}");
        assert!((cut[0].perimeter - (200.0 + 16.0 * PI)).abs() < 1e-9 && cut[0].perimeter_bound < 1e-6, "{cut:?}");
        let c = cut[0].centroid;
        let (x, y) = ((2400.0 * 30.0 - hole * 20.0) / area, (2400.0 * 20.0 - hole * 15.0) / area);
        assert!((c.x - x).det_hypot(c.y - y) < 1e-9 && (c.z - 10.0).abs() < 1e-9 && cut[0].centroid_bound < 1e-6, "{cut:?}");
        assert!(section_measure(&body, &at(30.0), 1e-6).unwrap().is_empty());
        assert!(section_measure(&body, &at(10.0), 0.0).is_err());
    }

    /// #6620: the section of a 60 x 40 x 25 block with a radius 8 hole along Z at (30, 20) by y = 20,
    /// through the hole's axis, is two regions of 22 x 25 = 550. Kept to x <= 10 it is one of
    /// 10 x 25 = 250, to z <= 12 as well 10 x 12 = 120; kept to z <= 12 alone two of 22 x 12 = 264;
    /// under the plane through (10, 20, 0) at 45 degrees, x + z <= 10, the triangle of 50. A
    /// half-space whose plane is the section's keeps it whole, one that hides the plane, y <= 15,
    /// nothing.
    #[test]
    fn a_section_is_kept_to_half_spaces() {
        type HalfSpace = (Vec3, Vec3);
        let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 25.0)).unwrap();
        let drill = cylinder(Vec3::new(30.0, 20.0, -5.0), Vec3::Z, 8.0, 40.0).unwrap();
        let body = crate::boolean(&block, &drill, BoolOp::Cut).unwrap().unwrap();
        let plane = Plane { origin: Vec3::new(0.0, 20.0, 0.0), x: Vec3::X, y: Vec3::Z };
        let x10 = (Vec3::new(10.0, 0.0, 0.0), Vec3::X);
        let z12 = (Vec3::new(0.0, 0.0, 12.0), Vec3::Z);
        let leaning = (Vec3::new(10.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0));
        let y = |y: f64| (Vec3::new(0.0, y, 0.0), Vec3::Y);
        let cases: [(&[HalfSpace], &[f64]); 7] = [
            (&[], &[550.0, 550.0]),
            (&[y(20.0)], &[550.0, 550.0]),
            (&[y(15.0)], &[]),
            (&[x10], &[250.0]),
            (&[x10, z12], &[120.0]),
            (&[z12], &[264.0, 264.0]),
            (&[leaning], &[50.0]),
        ];
        for (half_spaces, areas) in cases {
            let cut = plane_section_regions_within(&body, &plane, half_spaces, 1e-6).unwrap();
            assert_eq!(cut.len(), areas.len(), "{half_spaces:?}");
            for (region, expected) in cut.iter().zip(areas) {
                assert!((region.area() - expected).abs() < 1e-9, "{half_spaces:?}: {}", region.area());
            }
        }
        for bad in [(Vec3::X, Vec3::ZERO), (Vec3::new(f64::NAN, 0.0, 0.0), Vec3::X)] {
            assert!(matches!(plane_section_regions_within(&body, &plane, &[bad], 1e-6), Err(KernelError::Invalid(_))));
        }
    }

    /// The cylinder of radius 5 about Z cut by the plane through (0, 0, 20) at 45 degrees is the
    /// ellipse of semi-axes 5√2 and 5: area 25√2 π, perimeter 4 · 5√2 · E(1/2) with the complete
    /// elliptic integral E(m = 1/2) = 1.350643881047675 (Abramowitz & Stegun, table 17.1),
    /// centroid on the axis.
    #[test]
    fn a_slanted_section_of_a_cylinder_is_measured_as_its_ellipse() {
        let body = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 40.0).unwrap();
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 20.0), x: Vec3::new(FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2), y: Vec3::Y };
        let cut = section_measure(&body, &plane, 1e-6).unwrap();
        assert_eq!((cut.len(), cut[0].holes), (1, 0));
        let root2 = 2.0_f64.sqrt();
        assert!((cut[0].area - 25.0 * root2 * PI).abs() < 1e-6, "{cut:?}");
        assert!((cut[0].perimeter - 20.0 * root2 * 1.350_643_881_047_675).abs() < 1e-6, "{cut:?}");
        let c = cut[0].centroid;
        assert!(c.x.abs() < 1e-6 && c.y.abs() < 1e-6 && (c.z - 20.0).abs() < 1e-6, "{c:?}");
    }
}
