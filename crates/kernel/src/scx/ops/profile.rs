//! Sketch-based solids: extrude (every variant) and revolve, from SolidCraft profiles (`Region2`) on a plane.
//!
//! Each function answers the `HeldKernel`/`HeldBody` method of its name; `None` falls back to
//! solidcore (counted).
//!
//! The profile is planned as solidcore plans it (`crate::numbered`: segments numbered
//! per region, outer loop then holes, loops oriented, collinear lines joined where the caller
//! asks), handed to scx as a `scx_planar::Region` in a frame on the sketch plane, and built by
//! `scx_make::extrude` / `scx_make::revolve` / `scx_taper::extrude`. scx names each face by its
//! role (the wall of each segment, the caps), which gives the body the history solidcore gives
//! its own (`FaceOrigin::Profile { segment }`, `FaceOrigin::Cap { end }`, every edge new): the
//! router names the faces' construction sources from it.
//!
//! What scx builds differently from solidcore is refused, not returned: a wall over a run of
//! free-form pieces joined as one curve, arcs of one circle that scx joins into one wall where
//! solidcore keeps a face each, circles whose seams cannot all be put where solidcore puts them.

mod convert;

use crate::scx::gaps::{Gap, unported};
use scx_brep::op::Outcome as _;
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::Arc;

use crate::numbered::{NumberedLoop, NumberedRegion, number_regions};
use scx_brep::FaceId;
use scx_num::frame::Frame;
use scx_num::units::Length;
use scx_planar::{Region, Segment};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::history::{Change, FaceOrigin, FaceProv};
use solidcraft_kernel_api::{
    Axis2, BackendError, DraftCorner, ExtrudeSides, HeldBody, HeldHistory, Plane, Region2, RevolveSides, Seg2, Taper, Vec2, Vec3,
};

use crate::scx::{ScxBody, ScxKernel, held, point, vector, with_cx};
use convert::Map2;

fn invalid(what: impl Into<String>) -> BackendError {
    BackendError::Invalid(what.into())
}

/// A finite, orthonormal sketch frame (solidcore's `build::frame_ok`).
fn frame_ok(plane: &Plane) -> bool {
    plane.origin.is_finite()
        && plane.x.is_finite()
        && plane.y.is_finite()
        && (plane.x.len2() - 1.).abs() <= 1e-8
        && (plane.y.len2() - 1.).abs() <= 1e-8
        && plane.x.dot(plane.y).abs() <= 1e-8
}

fn finite(x: f64, what: &str) -> Result<f64, BackendError> {
    if x.is_finite() && x.abs() < 1e7 { Ok(x) } else { Err(invalid(format!("{what} = {x}"))) }
}

/// Solidcore's `build::region_ok`.
fn region_ok(r: &Region2) -> Result<(), BackendError> {
    if r.area().abs() < 1e-9 {
        return Err(invalid("profile has no area"));
    }
    Ok(())
}

fn numbered(r: &Region2) -> Result<NumberedRegion, BackendError> {
    number_regions(std::slice::from_ref(r)).pop().ok_or_else(|| invalid("profile"))
}

/// The profile segments `loops` sweep as scx's one region ([`plan_drawn`], whose region is all of
/// the profile): refused for a profile with a lobe, which only the straight extrusion builds.
fn plan(loops: &[&NumberedLoop], map: &Map2) -> Result<PlannedDrawn, BackendError> {
    let planned = plan_drawn(loops, map)?;
    match planned.drawn.lobes() {
        [] => Ok(planned),
        _ => Err(unported(Gap::ScxRefuses, "a profile with a circle outside its outline: scx builds the lobe only in a straight extrusion")),
    }
}

/// The face provenance of each face of `body` from scx's roles, as the history of a body made
/// from a profile: every face generated, every edge new.
fn history(body: &ScxBody, roles: &HashMap<FaceId, FaceProv>) -> Result<HeldHistory, BackendError> {
    let faces = body
        .ids()
        .faces
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let prov = roles.get(f).cloned();
            prov.map(|p| (i as u64, p)).ok_or_else(|| BackendError::Failed(format!("scx profile solid: face {i} has no role")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let edges = (0..body.ids().edges.len()).map(|j| (j as u64, Vec::new())).collect();
    Ok(HeldHistory { operands: 0, faces, edges })
}

fn profile_prov(numbers: &[usize]) -> FaceProv {
    let mut n = numbers.to_vec();
    n.sort_unstable();
    n.dedup();
    FaceProv { origins: n.into_iter().map(|segment| FaceOrigin::Profile { segment }).collect(), change: Change::Generated }
}

fn cap_prov(end: bool) -> FaceProv {
    FaceProv { origins: vec![FaceOrigin::Cap { end }], change: Change::Generated }
}

fn hold(body: scx_brep::Brep, roles: &HashMap<FaceId, FaceProv>) -> Result<Arc<dyn HeldBody>, BackendError> {
    let mut b = ScxBody::hold(body);
    b.history = Some(history(&b, roles)?);
    Ok(held(b))
}

/// The roles of an extrusion's (or tapered extrusion's) faces.
fn wall_roles(
    walls: &[Vec<FaceId>],
    numbers: &[Vec<Vec<usize>>],
    start: FaceId,
    end: Option<FaceId>,
) -> Result<HashMap<FaceId, FaceProv>, BackendError> {
    // A wall over a run of segments (`extrude_joined`) names every segment of the run.
    let mut segments: HashMap<FaceId, Vec<usize>> = HashMap::new();
    for (l, ws) in walls.iter().enumerate() {
        for (i, w) in ws.iter().enumerate() {
            let n = numbers.get(l).and_then(|l| l.get(i)).ok_or_else(|| BackendError::Failed("scx extrude: more walls than segments".into()))?;
            segments.entry(*w).or_default().extend(n);
        }
    }
    let mut roles: HashMap<FaceId, FaceProv> = segments.iter().map(|(f, n)| (*f, profile_prov(n))).collect();
    for (f, p) in [(Some(start), cap_prov(false)), (end, cap_prov(true))] {
        if let Some(f) = f
            && roles.insert(f, p).is_some()
        {
            return Err(unported(Gap::Profiles, "one scx face for a cap and a wall"));
        }
    }
    Ok(roles)
}

/// Which segments of `loops` go on the curve of the one before them (`joins[l][i]`, a loop's
/// first after its last): neighbouring free-form segments of one degree `one_curve` calls
/// pieces of one curve, which solidcore sweeps or turns as one wall over one B-spline
/// (`extrude_joined`, `revolve_joined`).
fn free_form_joins(loops: &[&NumberedLoop], one_curve: &dyn Fn(&Seg2, &Seg2) -> bool) -> Vec<Vec<bool>> {
    let joins = |s: &Seg2, t: &Seg2| convert::free_form_degree(s).is_some_and(|d| convert::free_form_degree(t) == Some(d)) && one_curve(s, t);
    loops
        .iter()
        .map(|l| {
            let n = l.lp.segs.len();
            (0..n).map(|i| n > 1 && matches!((l.lp.segs.get((i + n - 1) % n), l.lp.segs.get(i)), (Some(s), Some(t)) if joins(s, t))).collect()
        })
        .collect()
}

pub(crate) fn extrude(
    _k: &ScxKernel,
    plane: &Plane,
    regions: &[Region2],
    start: f64,
    end: f64,
    sides: ExtrudeSides<'_>,
) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
    Some((|| {
        if !frame_ok(plane) {
            return Err(invalid("extrude frame is not finite and orthonormal"));
        }
        let (start, end) = (finite(start, "start")?, finite(end, "end")?);
        let (lo, hi) = if end >= start { (start, end) } else { (end, start) };
        if hi - lo < 1e-6 {
            return Err(invalid("extrude distance is zero"));
        }
        if regions.is_empty() {
            return Err(invalid("no profile selected"));
        }
        let one_curve = match sides {
            ExtrudeSides::AsDrawn => None,
            ExtrudeSides::Whole(f) => Some(f),
        };
        regions.iter().map(|r| extrude_region(plane, r, lo, hi, one_curve)).collect()
    })())
}

fn extrude_region(
    plane: &Plane,
    r: &Region2,
    lo: f64,
    hi: f64,
    one_curve: Option<&dyn Fn(&Seg2, &Seg2) -> bool>,
) -> Result<Arc<dyn HeldBody>, BackendError> {
    region_ok(r)?;
    let mut n = numbered(r)?.oriented();
    if one_curve.is_some() {
        n = n.map_loops(|l| l.merged_lines(crate::build::continues_straight));
    }
    let loops: Vec<&NumberedLoop> = n.loops().collect();
    let joins = one_curve.map(|f| free_form_joins(&loops, f)).unwrap_or_default();
    let map = Map2::turned(0.0);
    let drawn = plan_drawn(&loops, &map)?;
    let x = plane.x;
    let z = plane.x.cross(plane.y);
    let frame = Frame::new(point(arr(plane.origin)), vector(arr(z)), vector(arr(x))).ok_or_else(|| invalid("extrude frame"))?;
    let span = scx_make::Span::new(Length::from_mm(lo), Length::from_mm(hi));
    let built = drawn.built_numbers()?;
    if drawn.drawn.lobes().is_empty() {
        let joins = drawn.built_joins(&joins);
        // Arcs of one circle in a run are one wall, as the pin's `join_circle_runs` makes them
        // before it extrudes (sc-911 G6, scx KS57S1).
        let made = with_cx(|cx| scx_make::extrude_arcs_joined(drawn.drawn.region(), &joins, &frame, span, cx))
            .map_err(|e| unported(Gap::ScxRefuses, format!("scx_make::extrude_arcs_joined: {e}")))?;
        let roles = wall_roles(&made.faces.walls, &built, made.faces.start, Some(made.faces.end))?;
        return hold(made.body, &roles);
    }
    // Lobes (whole circles of the outer loop outside it): each extruded beside the region in one
    // solid. `scx_make::extrude_drawn` joins only the parts of a halved segment, so a run of one
    // drawn curve's pieces is not one wall there.
    if joins.iter().flatten().any(|j| *j) {
        return Err(unported(
            Gap::ScxRefuses,
            "a profile with a circle outside its outline and a run of one curve's pieces: scx_make::extrude_drawn takes no joins",
        ));
    }
    let made = with_cx(|cx| scx_make::extrude_drawn_arcs_joined(&drawn.drawn, &frame, span, cx))
        .map_err(|e| unported(Gap::ScxRefuses, format!("scx_make::extrude_drawn_arcs_joined: {e}")))?;
    let mut roles = wall_roles(&made.faces.region.walls, &built, made.faces.region.start, Some(made.faces.region.end))?;
    for (j, lobe) in made.faces.lobes.iter().enumerate() {
        let circle = drawn
            .drawn
            .lobe_given(j)
            .and_then(|g| drawn.numbers_of(g))
            .ok_or_else(|| BackendError::Failed(format!("scx extrude: lobe {j} has no circle given")))?;
        for w in lobe.walls.iter().flatten() {
            roles.entry(*w).or_insert_with(|| profile_prov(circle));
        }
        for (f, p) in [(lobe.start, cap_prov(false)), (lobe.end, cap_prov(true))] {
            if roles.insert(f, p).is_some() {
                return Err(unported(Gap::Profiles, "one scx face for a cap and a wall"));
            }
        }
    }
    hold(made.body, &roles)
}

/// The profile segments `loops` sweep as scx's region as drawn ([`scx_planar::Region::drawn`]: a
/// whole circle in a loop with other segments taken out as a loop of its own, a cubic turning
/// past a half turn halved), with each given segment's numbers in the order given.
pub(crate) struct PlannedDrawn {
    pub(crate) drawn: scx_planar::Drawn,
    pub(crate) numbers: Vec<Vec<Vec<usize>>>,
}

impl PlannedDrawn {
    /// The numbers of the segment given at `at`.
    fn numbers_of(&self, at: scx_planar::SegmentRef) -> Option<&[usize]> {
        self.numbers.get(Self::index(at.in_loop))?.get(at.segment).map(Vec::as_slice)
    }

    /// The segment given that segment `i` of loop `l` of the region (as built) was made from.
    fn given(&self, l: usize, i: usize) -> Option<scx_planar::SegmentRef> {
        let in_loop = if l == 0 { scx_planar::LoopId::Outer } else { scx_planar::LoopId::Hole(l - 1) };
        self.drawn.given(scx_planar::SegmentRef { in_loop, segment: i })
    }

    /// The number of segments in each loop of the region as built.
    fn built_lengths(&self) -> Vec<usize> {
        let r = self.drawn.region();
        core::iter::once(r.outer().segments().len()).chain(r.holes().iter().map(|h| h.segments().len())).collect()
    }

    /// The numbers of each segment of the region as built: those of the segment given it was
    /// made from.
    pub(crate) fn built_numbers(&self) -> Result<Vec<Vec<Vec<usize>>>, BackendError> {
        self.built_lengths()
            .into_iter()
            .enumerate()
            .map(|(l, n)| {
                (0..n)
                    .map(|i| {
                        self.given(l, i)
                            .and_then(|g| self.numbers_of(g))
                            .map(<[usize]>::to_vec)
                            .ok_or_else(|| BackendError::Failed(format!("scx region as drawn: segment {i} of loop {l} has no segment given")))
                    })
                    .collect()
            })
            .collect()
    }

    /// `joins` of the segments given (`joins[l][i]`, a loop's first after its last) as the joins
    /// of the region as built: a later part of a halved segment goes on the part before it
    /// ([`scx_planar::Drawn::joins`]), and a segment's first part goes on the segment before it
    /// where the given segments join.
    pub(crate) fn built_joins(&self, joins: &[Vec<bool>]) -> Vec<Vec<bool>> {
        let halves = self.drawn.joins();
        let given_len = |l: scx_planar::LoopId| self.numbers.get(Self::index(l)).map_or(0, Vec::len);
        self.built_lengths()
            .into_iter()
            .enumerate()
            .map(|(l, n)| {
                (0..n)
                    .map(|i| {
                        if halves.get(l).and_then(|h| h.get(i)).copied().unwrap_or(false) {
                            return true;
                        }
                        let (Some(at), Some(before)) = (self.given(l, i), self.given(l, (i + n - 1) % n)) else { return false };
                        let m = given_len(at.in_loop);
                        let follows = before.in_loop == at.in_loop && m > 1 && before.segment == (at.segment + m - 1) % m;
                        follows && joins.get(Self::index(at.in_loop)).and_then(|j| j.get(at.segment)).copied().unwrap_or(false)
                    })
                    .collect()
            })
            .collect()
    }

    fn index(l: scx_planar::LoopId) -> usize {
        match l {
            scx_planar::LoopId::Outer => 0,
            scx_planar::LoopId::Hole(k) => k + 1,
        }
    }
}

fn plan_drawn(loops: &[&NumberedLoop], map: &Map2) -> Result<PlannedDrawn, BackendError> {
    let mut segs: Vec<Vec<Segment>> = Vec::with_capacity(loops.len());
    let mut numbers = Vec::with_capacity(loops.len());
    for l in loops {
        segs.push(l.lp.segs.iter().map(|s| convert::segment(s, map)).collect::<Result<_, _>>()?);
        numbers.push((0..l.lp.segs.len()).map(|i| l.numbers(i).to_vec()).collect());
    }
    let mut it = segs.into_iter();
    let outer = it.next().ok_or_else(|| invalid("a profile with no loop"))?;
    let drawn = Region::drawn(outer, it.collect(), scx_num::units::Resolution::default())
        .map_err(|e| unported(Gap::ScxRefuses, format!("scx_planar::Region::drawn refuses a profile solidcore takes ({e})")))?;
    Ok(PlannedDrawn { drawn, numbers })
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The material of `regions` on `plane`, overlapping ones merged, extruded from `start` to `end`:
/// SolidCraft's planar union and extrusion on scx (`crate::prism::extrude_planar_regions`), held.
/// The router calls that directly when scx is the active kernel; this is the kernel's entry for a
/// caller that asks scx by name.
pub(crate) fn extrude_material(
    _k: &ScxKernel,
    plane: &Plane,
    regions: &[Region2],
    start: f64,
    end: f64,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    Some(
        crate::prism::extrude_planar_regions(plane, regions, start, end)
            .map_err(BackendError::from)
            .and_then(|body| body.held.ok_or_else(|| BackendError::Failed("planar material extrusion: a body with no B-rep".into()))),
    )
}

pub(crate) fn extrude_tapered(_k: &ScxKernel, plane: &Plane, region: &Region2, taper: &Taper) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    Some((|| {
        let (from, to, foot, angle) =
            (finite(taper.from, "start")?, finite(taper.to, "distance")?, finite(taper.foot, "foot")?, finite(taper.angle, "taper")?);
        if !frame_ok(plane) {
            return Err(invalid("extrude frame is not finite and orthonormal"));
        }
        if to - from <= 1e-6 {
            return Err(invalid("extrude distance is zero"));
        }
        if !(0.0..(to - from) * 0.5).contains(&foot) {
            return Err(invalid(format!("taper foot = {foot}")));
        }
        if angle.abs() >= std::f64::consts::FRAC_PI_2 - 1e-3 {
            return Err(invalid("taper must be between −90° and 90°"));
        }
        region_ok(region)?;
        if from != 0.0 {
            return Err(unported(
                Gap::TaperFromFoot,
                "scx_taper::extrude takes the region as the section at the span's start: a tapered extrusion whose profile section lies inside or outside its span (Taper.from != 0) needs the section height as an input",
            ));
        }
        if angle == 0.0 {
            return Err(unported(Gap::Profiles, "a tapered extrusion with no taper (solidcore builds it as a prism)"));
        }
        let n = numbered(region)?.oriented().map_loops(|l| l.merged_lines(crate::build::continues_straight));
        let loops: Vec<&NumberedLoop> = n.loops().collect();
        let map = Map2::turned(0.0);
        let planned = plan(&loops, &map)?;
        // A cubic that turns past a half turn is halved for scx; its halves stay one wall.
        let (section, joins, numbers) = (planned.drawn.region(), planned.built_joins(&[]), planned.built_numbers()?);
        let x = plane.x;
        let z = plane.x.cross(plane.y);
        let frame = Frame::new(point(arr(plane.origin)), vector(arr(z)), vector(arr(x))).ok_or_else(|| invalid("extrude frame"))?;
        let sign = if taper.dir_sign < 0.0 { -1.0 } else { 1.0 };
        let span = scx_make::Span::new(Length::from_mm(0.0), Length::from_mm(sign * to));
        let corner = match taper.corner {
            DraftCorner::PreserveCurvature => scx_planar::Corner::Extend,
            DraftCorner::Tangent => scx_planar::Corner::Tangent,
            DraftCorner::Round => scx_planar::Corner::Round,
        };
        // solidcore's taper grows the section; scx's positive angle narrows it.
        let t = scx_taper::Taper::new(-angle, corner);
        // A foot: scx's footed extrusion (the prism, the steeper slope from the knee, their
        // union), each wall's foot and slope both the segment's, as solidcore names them.
        let (body, start, ends, walls, corners, warnings) = if foot > 0.0 {
            let made = with_cx(|cx| scx_taper::extrude_footed_joined(section, &joins, &frame, span, t, Length::from_mm(foot), cx))
                .map_err(|e| unported(Gap::ScxRefuses, format!("scx_taper::extrude_footed_joined: {e:?}")))?;
            let f = made.faces;
            let walls: Vec<Vec<Vec<FaceId>>> = f
                .walls
                .iter()
                .map(|l| {
                    // each of a segment's faces once: the sloped walls of one held in pieces can share their foot
                    let once = |w: &Vec<[FaceId; 2]>| {
                        let mut faces: Vec<FaceId> = Vec::new();
                        for &face in w.iter().flatten() {
                            if !faces.contains(&face) {
                                faces.push(face);
                            }
                        }
                        faces
                    };
                    l.iter().map(once).collect()
                })
                .collect();
            (made.body, f.start, f.ends, walls, f.corners, f.warnings)
        } else {
            let made = with_cx(|cx| scx_taper::extrude_joined(section, &joins, &frame, span, t, cx))
                .map_err(|e| unported(Gap::ScxRefuses, format!("scx_taper::extrude_joined: {e}")))?;
            let f = made.faces;
            (made.body, f.start, f.ends, f.walls, f.corners, f.warnings)
        };
        // No end cap: the walls close to an apex or a ridge below the end. Several: the section
        // splits on the way; each piece's cap is an end cap.
        let ends: Vec<FaceId> = ends.to_vec();
        let mut roles = HashMap::new();
        for (l, ws) in walls.iter().enumerate() {
            for (i, faces) in ws.iter().enumerate() {
                let n = numbers.get(l).and_then(|l| l.get(i)).ok_or_else(|| BackendError::Failed("scx taper: more walls than segments".into()))?;
                for f in faces {
                    roles.insert(*f, profile_prov(n));
                }
            }
        }
        roles.insert(start, cap_prov(false));
        for end in ends {
            roles.insert(end, cap_prov(true));
        }
        // A corner rule's wall comes from no profile segment in solidcore's history.
        for (_, f) in &corners {
            roles.insert(*f, FaceProv { origins: Vec::new(), change: Change::Generated });
        }
        let held = hold(body, &roles)?;
        crate::validation::ended_short(&warnings);
        crate::scx::warned::say("extrusion", None, &warnings, |k| matches!(k, scx_brep::op::WarningKind::EndedShort { .. }));
        Ok(held)
    })())
}

/// How near the axis (mm) a profile corner between two lines goes onto it (solidcore's
/// `build::AXIS_SNAP`).
const AXIS_SNAP: f64 = 1e-4;

pub(crate) fn revolve(
    _k: &ScxKernel,
    plane: &Plane,
    regions: &[Region2],
    axis: Axis2,
    angle: f64,
    _whole: bool,
    sides: RevolveSides<'_>,
) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
    Some((|| {
        let angle = finite(angle, "angle")?;
        if angle.abs() < 1e-6 {
            return Err(invalid("revolve angle is zero"));
        }
        let d = axis.dir.normalized().ok_or_else(|| invalid("revolve axis has no direction"))?;
        if regions.is_empty() {
            return Err(invalid("no profile selected"));
        }
        if !frame_ok(plane) {
            return Err(invalid("revolve frame is not finite and orthonormal"));
        }
        regions.iter().map(|r| revolve_region(plane, r, axis.origin, d, angle, sides)).collect()
    })())
}

fn revolve_region(
    plane: &Plane,
    r: &Region2,
    axis_origin: Vec2,
    d: Vec2,
    angle: f64,
    sides: RevolveSides<'_>,
) -> Result<Arc<dyn HeldBody>, BackendError> {
    region_ok(r)?;
    let o = plane.to_world(axis_origin);
    let axis = plane.dir_to_world(d);
    // Points on the axis go exactly onto it, as solidcore's revolve puts them.
    let curved_ends: Vec<Vec2> =
        r.loops().flat_map(|l| &l.segs).filter(|s| !matches!(s, Seg2::Line { .. })).flat_map(|s| [s.start(), s.end()]).collect();
    let snap = |p: Vec2| {
        let along = (p - axis_origin).dot(d);
        let q = axis_origin + d * along;
        let reach = if curved_ends.iter().any(|c| c.dist(p) < 1e-9) { 1e-7 } else { AXIS_SNAP };
        if p.dist(q) < reach { q } else { p }
    };
    let snap_loop = |l: &solidcraft_kernel_api::Loop2| solidcraft_kernel_api::Loop2 {
        segs: l
            .segs
            .iter()
            .map(|s| match *s {
                Seg2::Line { a, b } => Seg2::Line { a: snap(a), b: snap(b) },
                other => other,
            })
            .collect(),
    };
    let snapped = Region2 { outer: snap_loop(&r.outer), holes: r.holes.iter().map(snap_loop).collect() };
    let on_axis = |p: Vec2| d.cross(p - axis_origin).abs() < 1e-9;
    let axis_run = |s: &Seg2, t: &Seg2| {
        let (a, b, c) = (s.start(), s.end(), t.end());
        on_axis(a) && on_axis(b) && on_axis(c) && (b - a).dot(c - b) > 0.0
    };
    let given = numbered(&snapped)?.map_loops(|l| l.merged_lines(axis_run));
    // The side of the axis the profile is on: its point farthest from the axis.
    let (mut neg, mut pos) = (false, false);
    let mut far = (0.0, r.centroid());
    for p in given.outer.lp.polyline(1e-3).iter() {
        let s = d.cross(*p - axis_origin);
        neg |= s < -1e-7;
        pos |= s > 1e-7;
        if s.abs() > far.0 {
            far = (s.abs(), *p);
        }
    }
    if neg && pos {
        return Err(invalid("the profile crosses the revolve axis"));
    }
    let c = plane.to_world(far.1);
    let radial = (c - o) - axis * (c - o).dot(axis);
    let normal = plane.x.cross(plane.y);
    let angle = if axis.cross(radial).dot(normal) < 0.0 { -angle } else { angle };
    let (k, turn) = if angle < 0.0 { (axis * -1.0, -angle) } else { (axis, angle) };
    let turn = turn.min(TAU);
    let x = radial.normalized().ok_or_else(|| unported(Gap::Profiles, "a revolve profile with no point off its axis"))?;
    let n = given.oriented();
    let loops: Vec<&NumberedLoop> = n.loops().collect();
    // Which walls are one: arcs of one circle, and segments `sides` calls pieces of one curve.
    let (join_arcs, one_curve) = match sides {
        RevolveSides::AsDrawn => (false, None),
        RevolveSides::JoinArcs => (true, None),
        RevolveSides::JoinFreeForm(f) => (false, Some(f)),
        RevolveSides::JoinArcsAndFreeForm(f) => (true, Some(f)),
    };
    let joins = one_curve.map_or_else(Vec::new, |f| free_form_joins(&loops, f));
    // Sketch coordinates onto the frame's: x from the axis toward the profile, y along the axis.
    let px = axis_origin;
    // In the sketch's own numbers, not by the frame's directions in the model, whose rounding on a
    // slanted plane left points of the axis about 2e-15 mm beside it: scx puts such an end on the axis and
    // says that it merged a face (PF9532).
    let side = if d.cross(far.1 - axis_origin) < 0.0 { -1.0 } else { 1.0 };
    let along = if angle < 0.0 { -1.0 } else { 1.0 };
    let m = [[-side * d.y, side * d.x], [along * d.x, along * d.y]];
    let map = Map2 { m, o: [-(m[0][0] * px.x + m[0][1] * px.y), -(m[1][0] * px.x + m[1][1] * px.y)], on_axis: true };
    let planned = plan(&loops, &map)?;
    let (section, joins, numbers) = (planned.drawn.region(), planned.built_joins(&joins), planned.built_numbers()?);
    let frame = Frame::new(point(arr(o)), vector(arr(x.cross(k))), vector(arr(x))).ok_or_else(|| invalid("revolve frame"))?;
    let full = turn >= TAU - 1e-9;
    let t = if full { scx_make::Turn::Full } else { scx_make::Turn::Partial { from: 0.0, to: turn } };
    // `revolve_arcs_joined` makes a run of arcs of one circle one wall; `revolve_joined` keeps
    // each arc as its own wall (scx KS57S3).
    let made = if join_arcs {
        with_cx(|cx| scx_make::revolve_arcs_joined(section, &joins, &frame, t, cx))
            .map_err(|e| unported(Gap::ScxRefuses, format!("scx_make::revolve_arcs_joined: {e}")))?
    } else {
        with_cx(|cx| scx_make::revolve_joined(section, &joins, &frame, t, cx))
            .map_err(|e| unported(Gap::ScxRefuses, format!("scx_make::revolve_joined: {e}")))?
    };
    crate::scx::warned::say_all("revolve", None, &made.warnings());
    // Each wall's segments: a run of arcs of one circle (`join_arcs`) or of one curve (`joins`).
    let mut walls: HashMap<FaceId, Vec<usize>> = HashMap::new();
    for (l, ws) in made.faces.walls.iter().enumerate() {
        for (i, w) in ws.iter().enumerate() {
            let numbers =
                numbers.get(l).and_then(|l| l.get(i)).ok_or_else(|| BackendError::Failed("scx revolve: more walls than segments".into()))?;
            match w {
                // A revolve never names a buried wall (scx_make::Wall::Buried is a sweep's).
                scx_make::Wall::OnAxis | scx_make::Wall::Buried => {}
                scx_make::Wall::Face(f) => walls.entry(*f).or_default().extend(numbers),
                // a segment scx holds as several pieces that are not one wall
                scx_make::Wall::Pieces(faces) => {
                    for &f in faces {
                        walls.entry(f).or_default().extend(numbers);
                    }
                }
                scx_make::Wall::Split { .. } => {
                    return Err(unported(
                        Gap::RevolveOptions,
                        "scx_make::revolve splits a segment touching the axis inside itself into two walls: not compared against solidcore's one",
                    ));
                }
            }
        }
    }
    let mut roles: HashMap<FaceId, FaceProv> = walls.iter().map(|(f, n)| (*f, profile_prov(n))).collect();
    if let Some(s) = made.faces.start {
        roles.insert(s, cap_prov(false));
    }
    if let Some(e) = made.faces.end {
        roles.insert(e, cap_prov(true));
    }
    hold(made.body, &roles)
}
