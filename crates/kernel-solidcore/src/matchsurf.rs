//! Surface matching: rebuild a surface body's face so that one boundary of it meets a picked
//! edge chain of another body up to a requested continuity (G1, G2 or G3), while the boundary
//! opposite it does not move.
//!
//! A match is the bridge core ([`crate::bridge`]) pointed at a different pair of boundaries. One
//! end reads its position, tangent, curvature and change of curvature from the *target's* face
//! along the picked chain — that is the end that moves. The other end reads them from the body's
//! own surface along the boundary opposite it, built through the original boundary's own points:
//! a match may shape the middle, never that seam. In between the cross-sections are the bridge's
//! cubic Hermites, whose crown is free, so the crown whose surface stays closest to the original
//! one — sampled on a grid and measured against it — is the one kept: a match moves the seam and
//! as little else as the conditions allow.
//!
//! Which boundary of the face moves is read off the geometry: the one nearest the picked chain.
//! The order a match may ask for is read off the target the same way: a chain that several faces
//! of the target meet, with shapes that part company, is a seam the target itself does not hold
//! beyond that order, and no surface can be told to carry a condition the target has not got.
//!
//! The face's holes are kept: the rebuilt surface is cut along each inner loop of the face,
//! dropped square onto it ([`keep_holes`]). A hole that would not come out a hole of the rebuilt
//! face is refused with the reason, never left out. So is a notch cut into a side the match
//! rebuilds between its two ends ([`side_trims`], [`keep_side_trims`]): it is cut again where it
//! was when the rebuilt side still runs through its ends, and refused otherwise. A trim of the
//! outer boundary at the kept side (a corner cut there, a notch in it, a cut from its corner) is
//! cut again where it was too; where the kept side's edges no longer span that side, the match
//! reads it whole, along the surface's own parameter line ([`kept_side_whole`]). Where such a
//! trim cannot be kept, the match is built as it was before those trims were carried, without
//! it, and its warning names the trim and why: never refused where it built before, never lost
//! without a word (#34302).
//!
//! The sheet's other faces are kept too, joined to the rebuilt one where its boundary still meets
//! them ([`crate::match_sheet`], #36287). A match saved before that asks for the rebuilt face alone,
//! as it was made (`keep_others` of [`match_surface_with_warning`]).

use cad_geom::axis_geom::{direction_square_to, normal_holding, sine_between};
use cad_geom::det::DetMath;
use cad_geom::facing::opposed;
use cad_geom::values::UnitVec3;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::{ExactSurface, faces_oppose};
use solidcore_record::Vec3;
use solidcore_record::brep::{self as b};
use solidcraft_geom::prelude::*;
use solidcraft_smlib::sweeps::Curve;

use crate::body::Body;
use crate::bridge::{self, Continuity, Frame};
use crate::history::{Change, EdgeProv, History};
use crate::surfaces::Chain;
use crate::{KernelError, Result};

/// How a face matched to a curve on its own leaves that curve, over this kernel's body.
pub type CurveMeets<'a> = solidcraft_kernel_api::op_values::CurveMeets<'a, Body>;

/// Stations a match reads along the seam and along the boundary it keeps.
const STATIONS: usize = 33;

/// The most stations a match reads where 33 leave its kept side off the edges other faces of the
/// sheet share there ([`Seam::refined`]): four doublings, each some sixteen times nearer along a
/// smooth edge.
const MOST_STATIONS: usize = 513;

/// Samples each way of the grid the rebuilt surface is compared with the original on.
const GRID: usize = 7;

/// The crowns the match tries at each end: [`crate::bridge::bridge`]'s free knob, which shapes
/// the middle without touching either end's conditions.
const CROWNS: [f64; 5] = [-0.5, 0.0, 0.5, 1.0, 2.0];

/// Points a caller may pick one face with.
const MAX_PICKS: usize = 64;

/// Samples per edge of a chain, for lengths and distances.
const PER_EDGE: usize = 32;

/// A seam is credited with G1 when its normals agree this closely (degrees), with G2 when the
/// two curvature vectors agree within this fraction of the larger of them, and with G3 when the
/// change of curvature agrees within this fraction of the curvature over the body's size.
const G1_DEG: f64 = 0.05;
const G2_REL: f64 = 5e-3;
const G3_REL: f64 = 5e-2;

/// Two faces of the target count as meeting each other at the picked chain when their normals
/// agree this closely, their curvature within this fraction of the larger, and their change of
/// curvature within this fraction of the curvature over the body's size.
const SUPPLY_DEG: f64 = 0.05;
const SUPPLY_REL: f64 = 2e-2;
const SUPPLY_BEND_REL: f64 = 1e-1;

/// Rebuild the face of `body` picked by `faces` (points on it) so that its boundary nearest the
/// chain of `target`'s edges picked by `target_pick` takes that chain's place and repeats the
/// target's own shape along it up to `order` — position, tangent, curvature vector, and the
/// change of that curvature vector along the direction the match leaves in. The boundary
/// opposite keeps its place and the original surface's own frame, and the middle is shaped to
/// stay as close to the original surface as the conditions allow, and the face's holes and the
/// trims of its outer boundary clear of the moved side are cut in it where they were
/// ([`keep_holes`], [`keep_side_trims`]). The body's other faces stay as they are, joined to the
/// rebuilt face wherever its boundary still runs along the edges they shared
/// ([`crate::match_sheet::put_back`]). Its history is over `[body, target]`: the face is the
/// body's face, modified, the others kept; a one-face sheet's edges are new. With it comes a
/// warning where a trim at the kept side could not be kept and the face was rebuilt without it
/// ([`lost`]), naming it and why, where a face next to the rebuilt one is no longer joined to it
/// all along their edge, where the rebuilt face crosses another, and where it or the faces joined to
/// it face another way than one would expect ([`crate::match_sheet::AGAINST`],
/// [`crate::match_sheet::TURNED`]).
///
/// Without `keep_others` the result is what 0.74.0 made of a sheet, for the matches saved by it and
/// before: the rebuilt face alone, its kept side through [`STATIONS`] stations whatever shared it, and of
/// several faces on one surface the first, not the picked one.
pub fn match_surface_with_warning(
    body: &Body,
    faces: &[Vec3],
    target: &Body,
    target_pick: &[Vec3],
    order: Continuity,
    turned_side: bool,
    keep_others: bool,
) -> Result<(Body, Option<String>)> {
    body.require_brep("match")?;
    target.require_brep("match")?;
    if !body.is_surface() {
        return Err(KernelError::Invalid("match rebuilds a surface body: this one is closed".into()));
    }
    let (record, target_record) = (body.record(), target.record());
    let reach = body.size() * 0.05 + 1e-6;
    let trimmed: Trimmed = &|p| body.faces_within(p, reach);
    let (face, unsure) = face_near(body, faces, reach, keep_others.then_some(trimmed))?;
    let original = Patch::of(record, face)?;
    let chain = bridge::chain(target, target_pick)?;
    let line = chain_polyline(target_record, &chain)?;
    let sides = Sides::read(body, face, &original, &line)?;
    let (mid_near, mid_far) = (sides.mid_near, sides.mid_far);
    // Which face of the target the match continues from, and how much of the requested order the
    // target itself holds along that chain, for a match that leaves the chain's middle towards a
    // point.
    let continued = |towards: Vec3| -> Result<(Vec3, Vec<(usize, f64)>, Continuity)> {
        let leave = (towards - mid_near)
            .normalized()
            .filter(|l| l.is_finite())
            .ok_or_else(|| KernelError::Invalid("the far boundary sits on the picked chain: there is nothing to match".into()))?;
        let candidates = support_faces(target, &chain, &line, leave)?;
        let supply = supply_order(target, &candidates, &chain, leave)?;
        Ok((leave, candidates, supply))
    };
    let holds = |found: &(Vec3, Vec<(usize, f64)>, Continuity)| order.conditions() <= found.2.conditions();
    // The match leaves towards the middle of the side it keeps. A closed rim's middle is only the
    // point opposite its start, so from one it leaves towards that side's nearest point; where no
    // one face of the target holds that direction, the kept side's middle decides, as it did for
    // every rim.
    let found = if bridge::chain_closes(target, &chain) {
        let nearest_kept = match body.closest_to_point(&[], &sides.far_pool, mid_near.into()) {
            Err(e) if stops(&e) => return Err(e),
            found => found.ok().flatten().map_or(mid_far, |c| c.to.into()),
        };
        match continued(nearest_kept) {
            Err(e) if stops(&e) => return Err(e),
            Ok(found) if holds(&found) => found,
            first => match continued(mid_far) {
                Err(e) if stops(&e) => return Err(e),
                Ok(found) if holds(&found) => found,
                _ => first?,
            },
        }
    } else {
        continued(mid_far)?
    };
    let (leave, candidates, supply) = found;
    if order.conditions() > supply.conditions() {
        return Err(KernelError::Invalid(format!(
            "the target's own surfaces part company at the picked edges: they hold only {} there, so a seam cannot hold {}",
            supply.as_str(),
            order.as_str()
        )));
    }
    let Some(&(target_face, _)) = candidates.first() else {
        return Err(KernelError::Invalid("no face of the target holds the picked edges".into()));
    };
    // The rebuilt face takes the target's own sense at the seam: the two surfaces then meet the
    // same way round, which is what a stitch, a thicken or a display of the result reads. It is
    // turned where its normal at the seam's middle opposes the target's there.
    // The sense counts: a target turned over (Reverse Normal) points against its surface's own
    // normal (#42459).
    let turned = turned_side && !crate::surfaces::face_sides(target_record).get(target_face).copied().unwrap_or(true);
    let target_sense = if turned { -1.0 } else { 1.0 };
    let target_normal = Patch::of(target_record, target_face)?.normal_near(mid_near).map(|(t, _)| t * target_sense);
    let opposes = |m: Vec3| target_normal.is_some_and(|t| m.dot(t) < 0.0);
    // The seam, whose stations read what the target does there along the direction the match
    // leaves in.
    let seam = Seam {
        near: Near::Chain(target, target_face, &chain),
        hold: if keep_others { crate::match_sheet::kept_side_shared(record, face, &sides.far_pool) } else { None },
        leave,
        order,
        original: &original,
        mid: mid_near,
        opposes: &opposes,
    };
    let (sheet, warning) = sides.carry(body, face, &original, &seam)?;
    if keep_others && record.faces.len() > 1 {
        let (out, notes) = among_others(body, Some((target, target_face)), face, &sheet, &sides)?;
        return Ok((out, said(unsure, warning, notes)));
    }
    let history = rebuilt_history(&[body, target], face, &sheet);
    Ok((sheet.with_history(history, &[body, target])?, warning))
}

/// All a match says of its result, in one warning.
fn said(unsure: Option<String>, warning: Option<String>, notes: Vec<String>) -> Option<String> {
    let said: Vec<String> = unsure.into_iter().chain(warning).chain(notes).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// `sheet`, face `face` of `body` rebuilt between `sides`, put back among the body's other faces
/// ([`crate::match_sheet::put_back`]), and what the user should know of it. `target` is the body
/// matched to and the face of it the match continues from; a match to a curve has none.
fn among_others(body: &Body, target: Option<(&Body, usize)>, face: usize, sheet: &Body, sides: &Sides) -> Result<(Body, Vec<String>)> {
    let record = body.record();
    // Whether the rebuilt face, which has the target's sense, faces against the one it takes
    // the place of among the sheet's other faces, which are then turned to it: read at the
    // middle of the kept side, where the two share their tangent plane.
    let used = |r: &b::Brep, f: usize| Some((Patch::of(r, f).ok()?.surface, crate::surfaces::face_sides(r).get(f) != Some(&false)));
    let oppose = |at: Vec3, a: (&b::Brep, usize), b: (&b::Brep, usize)| {
        let (a, b) = (used(a.0, a.1)?, used(b.0, b.1)?);
        faces_oppose(at, (&a.0, a.1), (&b.0, b.1))
    };
    let turn = oppose(sides.mid_far, (sheet.record(), 0), (record, face)) == Some(true);
    let (out, mut notes) = crate::match_sheet::put_back(body, target.map(|(t, _)| t), face, sheet, turn)?;
    // The faces joined to the rebuilt one turn together, so one of them tells it, read at the
    // middle of an edge it shares with it.
    let o = out.record();
    let origins = crate::match_sheet::origins(&out).unwrap_or_default();
    let now = origins.iter().position(|f| *f == face);
    let turned = now.and_then(|now| {
        crate::surface_extend::neighbours(o, now).into_iter().find_map(|g| {
            let e = o.edges.get(*crate::surface_extend::shared_edges(o, now, g).first()?)?;
            let (at, _) = ExactCurve::read(e.parameters()).ok()?.at(e.interval, 0.5)?;
            oppose(at, (o, g), (record, *origins.get(g)?))
        })
    });
    if turned == Some(true) {
        notes.push(crate::match_sheet::TURNED.into());
    }
    // The rebuilt face against the target as the target is used, at the middle of the seam: the
    // sheet may have closed, and a closed shell's faces all face outwards, or the target may be
    // used against its surface, whose own normal the rebuilt face takes without `turned_side`,
    // as in 0.74.0.
    if let (Some(now), Some((target, target_face))) = (now, target)
        && oppose(sides.mid_near, (o, now), (target.record(), target_face)) == Some(true)
    {
        notes.push(crate::match_sheet::AGAINST.into());
    }
    Ok((out, notes))
}

/// The history of a rebuilt face `sheet` over `operands`, the first of them the body whose face
/// `face` it is: that face, modified, its edges new.
fn rebuilt_history(operands: &[&Body], face: usize, sheet: &Body) -> History {
    History {
        operands: operands.len(),
        faces: vec![crate::record::from_face(0, face, Change::Modified)],
        edges: (0..sheet.edge_count()).map(|_| EdgeProv { faces: vec![0], origins: Vec::new() }).collect(),
    }
}

/// Rebuild the face of `body` picked by `faces` as [`match_surface_with_warning`] does, but so
/// that its boundary nearest `curve` (a sketch's curves, planar or in space, end to end) runs
/// along that curve, `meets` saying what the face does as it leaves it (#34058): the direction it
/// had at the boundary it moves (the seam is met in position), or the tangent plane of a
/// direction or of a surface the curve lies on. The rebuilt boundary passes through stations on
/// the curve itself, as many as keep it on the curve between them ([`bridge::CurveLine`]); a
/// curve with a corner, which no smooth boundary runs along, is refused. The body's other faces
/// stay with `keep_others`, as there. Its history is over `[body]`.
pub fn match_surface_to_curve(
    body: &Body,
    faces: &[Vec3],
    curve: crate::CurveSource<'_>,
    meets: CurveMeets<'_>,
    keep_others: bool,
) -> Result<(Body, Option<String>)> {
    body.require_brep("match")?;
    if !body.is_surface() {
        return Err(KernelError::Invalid("match rebuilds a surface body: this one is closed".into()));
    }
    let supports = match meets {
        CurveMeets::Surface(surface, picked) => Some(Supports::read(surface, picked)?),
        CurveMeets::Position | CurveMeets::Direction(_) => None,
    };
    if matches!(meets, CurveMeets::Direction(d) if UnitVec3::new(d).is_none_or(|d| !d.vec().is_finite())) {
        return Err(KernelError::Invalid("the direction the match meets the curve in has no length".into()));
    }
    let record = body.record();
    let reach = body.size() * 0.05 + 1e-6;
    let trimmed: Trimmed = &|p| body.faces_within(p, reach);
    let (face, unsure) = face_near(body, faces, reach, keep_others.then_some(trimmed))?;
    let original = Patch::of(record, face)?;
    let line = bridge::CurveLine::of(crate::boundary_network::source_curves("the target curve", curve)?)?;
    let sides = Sides::read(body, face, &original, &line.polyline())?;
    // The rebuilt face keeps the sense it had, turned over by Reverse Normal or not: a curve has
    // none of its own to give it.
    let sense = if crate::surfaces::face_sides(record).get(face).copied().unwrap_or(true) { 1.0 } else { -1.0 };
    let normal = original.normal_near(sides.mid_near).map(|(n, _)| n * sense);
    let opposes = |m: Vec3| normal.is_some_and(|n| opposed(m, n));
    let leave = UnitVec3::new(sides.mid_far - sides.mid_near)
        .map(UnitVec3::vec)
        .filter(|l| l.is_finite())
        .ok_or_else(|| KernelError::Invalid("the far boundary sits on the target curve: there is nothing to match".into()))?;
    let near = CurveEnd { line: &line, side: sides.near, meets, supports };
    let seam = Seam {
        near: Near::Curve(&near),
        hold: if keep_others { crate::match_sheet::kept_side_shared(record, face, &sides.far_pool) } else { None },
        leave,
        order: Continuity::G1,
        original: &original,
        mid: sides.mid_near,
        opposes: &opposes,
    };
    let (sheet, warning) = sides.carry(body, face, &original, &seam)?;
    if keep_others && record.faces.len() > 1 {
        let (out, notes) = among_others(body, None, face, &sheet, &sides)?;
        return Ok((out, said(unsure, warning, notes)));
    }
    let history = rebuilt_history(&[body], face, &sheet);
    Ok((sheet.with_history(history, &[body])?, warning))
}

/// What a match's moved side takes the place of: a chain of edges of a target's face, or a curve.
#[derive(Clone, Copy)]
enum Near<'a> {
    /// The target, its face the match continues from, and the chain of its edges.
    Chain(&'a Body, usize, &'a Chain),
    /// A curve on its own.
    Curve(&'a CurveEnd<'a>),
}

/// The curve a match's moved side runs along: its line, the side of the original face it takes
/// the place of, and what the rebuilt face does as it leaves it.
struct CurveEnd<'a> {
    line: &'a bridge::CurveLine,
    side: Side,
    meets: CurveMeets<'a>,
    /// The faces of the surface it meets, where it meets one.
    supports: Option<Supports<'a>>,
}

impl CurveEnd<'_> {
    /// The stations along the curve and along the kept side `far`, at least `count`, paired one to
    /// one ([`bridge::CurveLine::frames`]).
    fn frames(&self, seam: &Seam<'_>, far: (&Body, usize, &Chain), count: usize) -> Result<[Vec<Frame>; 2]> {
        self.line.frames(far, seam.leave, count, |stations| self.leaves(seam.original, stations))
    }

    /// The unit direction the rebuilt face leaves the curve in at each of `stations`: into the
    /// original face as that face ran from the side that moves, or the way across laid in the
    /// tangent plane the match is given.
    fn leaves(&self, original: &Patch, stations: &[bridge::CurveStation]) -> Result<Vec<Vec3>> {
        let normals = match (self.meets, &self.supports) {
            (CurveMeets::Direction(d), _) => stations
                .iter()
                .map(|s| {
                    normal_holding(s.tangent, d, ALONG_CURVE).ok_or_else(|| {
                        KernelError::Invalid("the direction given runs along the target curve: the two hold no tangent plane there".into())
                    })
                })
                .collect::<Result<Vec<_>>>()?,
            (CurveMeets::Surface(..), Some(supports)) => supports.normals(stations)?,
            (CurveMeets::Position | CurveMeets::Surface(..), _) => return stations.iter().map(|s| self.left(original, s.p)).collect(),
        };
        stations
            .iter()
            .zip(normals)
            .map(|(s, normal)| {
                direction_square_to(s.towards, normal).ok_or_else(|| {
                    KernelError::Invalid(
                        "the face would leave the target curve square to the tangent plane it is given: there is no direction there".into(),
                    )
                })
            })
            .collect()
    }

    /// The unit direction the original face leaves the side that moves in, beside `p`.
    fn left(&self, original: &Patch, p: Vec3) -> Result<Vec3> {
        let uv = original.parameters(p).ok_or_else(|| KernelError::Failed("match: the face has no point nearest the curve".into()))?;
        let (along, at) = if self.side.is_u() { (original.ranges[1], uv[1]) } else { (original.ranges[0], uv[0]) };
        let span = along.1 - along.0;
        let t = if span.abs() > 0.0 { ((at - along.0) / span).clamp(0.0, 1.0) } else { 0.0 };
        // The way the parameter grows: into the face from the side it starts at.
        let (_, tangent, ..) = original.seam_shape(self.side, t)?;
        Ok(if matches!(self.side, Side::U0 | Side::V0) { tangent } else { tangent * -1.0 })
    }
}

/// The faces of a surface a curve may lie on, each read once for all the curve's stations.
struct Supports<'a> {
    surface: &'a Body,
    faces: Vec<(usize, Patch)>,
}

impl Supports<'_> {
    /// Every face of `surface` that can be read, or the one at `picked` alone.
    fn read(surface: &Body, picked: Option<Vec3>) -> Result<Supports<'_>> {
        surface.require_brep("match")?;
        let r = surface.record();
        let only = match picked {
            None => None,
            Some(p) if !p.is_finite() => return Err(KernelError::Invalid("the point on the face to be tangent to is not finite".into())),
            Some(p) => {
                // As trimmed: a face's surface runs on past it.
                let at: Vec<(usize, [f64; 3])> = (0..r.faces.len()).map(|f| (f, p.into())).collect();
                let near = surface.closest_on_faces(&at)?.into_iter().enumerate().filter_map(|(f, c)| Some((f, c?.distance)));
                let reach = surface.size() * 0.05 + 1e-6;
                Some(
                    near.min_by(|a, b| a.1.total_cmp(&b.1))
                        .filter(|(_, d)| *d <= reach)
                        .map(|(f, _)| f)
                        .ok_or_else(|| KernelError::Invalid(format!("no face of the surface to be tangent to passes through {p}")))?,
                )
            }
        };
        let faces = (0..r.faces.len()).filter(|f| only.is_none_or(|x| x == *f)).filter_map(|f| Some((f, Patch::of(r, f).ok()?))).collect();
        Ok(Supports { surface, faces })
    }

    /// The normal of the surface at each of `stations`, all of them on it. Where the curve runs
    /// along an edge, the faces beside it hold it alike: the curve keeps to the face whose tangent
    /// planes hold the ways across best over the whole of it, and passes to another only as
    /// smoothly as that one carries it on, or where the face ends.
    fn normals(&self, stations: &[bridge::CurveStation]) -> Result<Vec<Vec3>> {
        let reach = self.surface.size() * 1e-6 + 1e-6;
        let off = || KernelError::Invalid("the target curve does not lie on the surface it is to be met along".into());
        // At each face and station the surface's normal and how much of the way across its tangent
        // plane holds; `None` where the station is not on the face, as trimmed.
        let mut held: Vec<Vec<Option<(Vec3, f64)>>> = Vec::new();
        for (face, patch) in &self.faces {
            let near: Vec<Option<(Vec3, f64)>> = stations
                .iter()
                .map(|s| {
                    let (n, _) = patch.normal_near(s.p).filter(|(_, d)| *d <= reach)?;
                    Some((n, sine_between(s.towards, n)?))
                })
                .collect();
            let there: Vec<(usize, [f64; 3])> = stations.iter().zip(&near).filter(|(_, n)| n.is_some()).map(|(s, _)| (*face, s.p.into())).collect();
            if there.is_empty() {
                continue;
            }
            let mut within = self.surface.closest_on_faces(&there)?.into_iter().map(|c| c.is_some_and(|c| c.distance <= reach));
            held.push(near.into_iter().map(|n| n.filter(|_| within.next().unwrap_or(false))).collect());
        }
        // The best way through the faces: what each holds summed over the stations, less, for each
        // change of face, the kink of its normal weighed against the whole of the curve.
        let kink = stations.len() as f64;
        let mut best: Vec<Option<f64>> = held.iter().map(|_| Some(0.0)).collect();
        let mut came: Vec<Vec<usize>> = Vec::new();
        for i in 0..stations.len() {
            let mut next: Vec<Option<f64>> = Vec::new();
            let mut from: Vec<usize> = Vec::new();
            for (f, at) in held.iter().enumerate() {
                let here = at.get(i).copied().flatten();
                let way = here.and_then(|(n, score)| {
                    let mut way: Option<(f64, usize)> = None;
                    for (g, (total, before)) in best.iter().zip(&held).enumerate() {
                        let Some(total) = *total else { continue };
                        let turned = match i.checked_sub(1).and_then(|i| before.get(i).copied().flatten()) {
                            Some((m, _)) if g != f => sine_between(m, n)?,
                            _ => 0.0,
                        };
                        let total = total + score - kink * turned;
                        // Where two are as good, the face the curve is on already.
                        if way.is_none_or(|(w, _)| total > w + 1e-9 || (g == f && total >= w - 1e-9)) {
                            way = Some((total, g));
                        }
                    }
                    way
                });
                next.push(way.map(|(total, _)| total));
                from.push(way.map_or(f, |(_, g)| g));
            }
            best = next;
            came.push(from);
        }
        let last = best.iter().enumerate().filter_map(|(f, total)| Some((f, (*total)?))).reduce(|a, b| if b.1 > a.1 + 1e-9 { b } else { a });
        let (mut face, _) = last.ok_or_else(off)?;
        let mut out: Vec<Vec3> = Vec::new();
        for (i, from) in came.iter().enumerate().rev() {
            out.push(held.get(face).and_then(|at| at.get(i).copied().flatten()).map(|(n, _)| n).ok_or_else(off)?);
            face = from.get(face).copied().ok_or_else(off)?;
        }
        out.reverse();
        Ok(out)
    }
}

/// How far (the sine of the angle) a direction must stand off a curve for the two to hold a
/// tangent plane ([`CurveEnd::leaves`]).
const ALONG_CURVE: f64 = 1e-3;

/// The two sides of a face a match works between, read before anything is built: the side it moves
/// (`near`) and the one it keeps (`far`), the body's accuracy, the edges of the outer loop along
/// the kept side, the runs of that loop it carries, and the middles of what the moved side takes
/// the place of and of the kept side.
struct Sides {
    near: Side,
    far: Side,
    tol: f64,
    far_pool: Vec<usize>,
    runs: Runs,
    /// Whether a carried run is one main did not carry (#34302).
    fresh: bool,
    far_edges: Option<Chain>,
    mid_near: Vec3,
    mid_far: Vec3,
}

impl Sides {
    /// The sides of `face` of `body` (`original` its patch) for a match whose moved side takes the
    /// place of `line`, a polyline.
    fn read(body: &Body, face: usize, original: &Patch, line: &[Vec3]) -> Result<Sides> {
        let record = body.record();
        let near = nearest_side(original, line)?;
        let far = near.opposite();
        let tol = body.size() * 1e-6 + 1e-9;
        // The kept side's own edges, and the runs of the outer loop the match carries (#34302):
        // read before anything is built, since they say which way the kept side is read. A run main
        // carried (a notch in a lateral side, #34649) is kept or refused as there, with one
        // exception: beside a cut that reads the kept side whole, its side is rebuilt from the kept
        // side's corner, not from the cut's end as main rebuilt it, so a notch main refused for that
        // is kept. The other runs are kept where they can be, and otherwise named in the warning of
        // main's own result.
        let far_pool = outer_side_pool(record, face, original, far, tol)?;
        let runs = side_trims(record, face, original, near, &far_pool, tol);
        let fresh = runs.carried.iter().any(|r| r.kind != Kind::Lateral);
        // Main's kept side, its edges chained: as main, a kept side whose edges break is refused
        // here unless a carried run reads it whole.
        let far_edges = if fresh { None } else { Some(side_edges(record, face, original, far, tol)?) };
        let (mid_near, mid_far) = (chain_mid(line)?, original.at(far, 0.5)?);

        Ok(Sides { near, far, tol, far_pool, runs, fresh, far_edges, mid_near, mid_far })
    }

    /// The face rebuilt from `seam` to the kept side, its holes and carried runs cut again, and
    /// the warning that names what could not be kept.
    fn carry(&self, body: &Body, face: usize, original: &Patch, seam: &Seam<'_>) -> Result<(Body, Option<String>)> {
        let at = Kept { body, face, original, far: self.far, tol: self.tol, far_pool: &self.far_pool, mid_far: self.mid_far };
        // Every carried run kept; where one main did not carry cannot be (a stop aside), main's own
        // result, its loss named in the warning: the match is never refused where main built it.
        let (sheet, warning) = if !self.fresh {
            (at.carry(seam, &self.runs, self.far_edges.as_ref())?, None)
        } else {
            match at.carry(seam, &self.runs, None) {
                Ok(sheet) => (sheet, None),
                Err(e) if stops(&e) => return Err(e),
                Err(e) => {
                    let lateral =
                        Runs { carried: self.runs.carried.iter().filter(|r| r.kind == Kind::Lateral).cloned().collect(), kept_side_rebuilt: false };
                    (at.carry(seam, &lateral, None)?, Some(format!("{} could not be kept: {}", lost(&self.runs.carried), reason(&e))))
                }
            }
        };

        Ok((sheet, warning))
    }
}

/// Whether failure `e` is a stop rather than the match's answer: the kernel failed inside, or
/// the work on this thread was stopped. It is passed on, never read as a trim that cannot be
/// kept.
fn stops(e: &KernelError) -> bool {
    crate::surface_extend::halts(e) || matches!(e, KernelError::Stopped(_))
}

/// The words of refusal `e`, without the "invalid input" its display puts first.
pub(crate) fn reason(e: &KernelError) -> String {
    match e {
        KernelError::Invalid(why) => why.clone(),
        e => e.to_string(),
    }
}

/// What a warning names as not kept: the carried runs main did not carry ([`Kind`]), by kind,
/// joined with "and" ("the corner cut at the kept side", "the 2 notches in the kept side").
fn lost(runs: &[Run]) -> String {
    let mut said = Vec::new();
    for (kind, one, many) in [
        (Kind::CornerCut, "the corner cut at the kept side", "corner cuts at the kept side"),
        (Kind::KeptNotch, "the notch in the kept side", "notches in the kept side"),
        (Kind::FromCorner, "the cut from a corner of the kept side", "cuts from the kept side's corners"),
    ] {
        match runs.iter().filter(|r| r.kind == kind).count() {
            0 => {}
            1 => said.push(one.to_string()),
            n => said.push(format!("the {n} {many}")),
        }
    }
    said.join(" and ")
}

/// The face a match rebuilds, read at its kept side: `face` of `body`, `original` its tensor
/// patch, `far` its kept side, `tol` the body's accuracy, `far_pool` the edges of its outer loop
/// along that side ([`outer_side_pool`]), `mid_far` the middle of that side.
struct Kept<'a> {
    body: &'a Body,
    face: usize,
    original: &'a Patch,
    far: Side,
    tol: f64,
    far_pool: &'a [usize],
    mid_far: Vec3,
}

impl Kept<'_> {
    /// The rebuilt face, its holes and the carried runs of `runs` cut where they were. A run
    /// that leaves the kept side between its corners (a corner cut, a notch in that side) means
    /// the kept side's edges no longer span it: the side is then read whole, along the surface's
    /// own parameter line ([`kept_side_whole`]); otherwise it is read along its edges, chained
    /// ([`side_edges`], or `far_edges` where they are already: main's path, bit for bit where only
    /// lateral runs are carried). Refused where the kept
    /// side cannot be read whole: another run leaves it there into the moved side (a tapered
    /// sheet's slanted side, which the match rebuilds from the kept edges' end and a side read
    /// whole would replace), or reading it fails (a stop is passed on as it is).
    fn carry(&self, seam: &Seam<'_>, runs: &Runs, far_edges: Option<&Chain>) -> Result<Body> {
        let record = self.body.record();
        let whole = runs.carried.iter().any(|r| r.leaves_kept);
        if whole && runs.kept_side_rebuilt {
            return Err(side_trim_does_not_fit(
                "the outer boundary also runs from the kept side into the moved side, so the kept side cannot be read whole",
            ));
        }
        let (sheet, keep) = if whole {
            kept_side_whole(self.body, self.face, self.original, self.far, self.tol)
                .and_then(|(side, edges)| {
                    let sheet = seam.rebuild(&side, 0, &edges)?;
                    // A point of the kept side's edges no carried run runs along (a notch's
                    // floor shallower than the side's band is one of them).
                    let in_runs = |e: &usize| runs.carried.iter().any(|r| r.edges.iter().any(|u| u.edge as usize == *e));
                    let kept_edges: Vec<usize> = self.far_pool.iter().copied().filter(|e| !in_runs(e)).collect();
                    Ok((sheet, kept_point(self.body, &kept_edges)?))
                })
                .map_err(|e| if stops(&e) { e } else { side_trim_does_not_fit(&format!("the kept side cannot be read whole ({e})")) })?
        } else {
            let far_edges = match far_edges {
                Some(chain) => chain.clone(),
                None => side_edges(record, self.face, self.original, self.far, self.tol)?,
            };
            (seam.rebuild(self.body, self.face, &far_edges)?, self.mid_far)
        };
        // The face's holes are part of the design, not of the boundary a match rebuilds: each is
        // carried onto the rebuilt surface, cut where it was (#34058). So is a trim of the outer
        // boundary that keeps clear of the moved side (#34302): a notch in a side the match
        // rebuilds between its two ends, a corner cut or a notch at the kept side, its ends read
        // against the rebuilt surface over its whole box, before anything is cut from it.
        let trims: Vec<Vec<b::OrientedEdge>> = runs.carried.iter().map(|r| r.edges.clone()).collect();
        let rebuilt = if trims.is_empty() { None } else { Some(Patch::of(sheet.record(), 0)?) };
        let sheet = keep_holes(record, self.face, self.far_pool, sheet, keep)?;
        match rebuilt {
            Some(rebuilt) => keep_side_trims(record, &trims, &rebuilt, sheet, self.mid_far, keep),
            None => Ok(sheet),
        }
    }
}

/// What a match builds its surface from, but the kept side: the picked chain (the target, its face
/// the match continues from, and the chain), the direction the match leaves in, the order asked
/// for, the face as it was (the rebuilt surface stays as close to it as it can), the middle of the
/// picked chain, and whether a normal there opposes the target's (the rebuilt face then turns, to
/// take the target's sense).
struct Seam<'a> {
    near: Near<'a>,
    /// How near the kept side's edges the rebuilt one must run to be sewn to the faces that share
    /// them ([`crate::match_sheet::kept_side_shared`]); `None` where no other face does.
    hold: Option<f64>,
    leave: Vec3,
    order: Continuity,
    original: &'a Patch,
    mid: Vec3,
    opposes: &'a dyn Fn(Vec3) -> bool,
}

/// The stations of a match's two sides, that many of each, paired one to one ([`Seam::stations`]).
type Closer<'a> = &'a dyn Fn(usize) -> Result<[Vec<Frame>; 2]>;

impl Seam<'_> {
    /// The `count` stations a match is built between, paired one to one: what the target does along
    /// the picked chain, and what the kept side `far` (a body, its face and a chain of its edges)
    /// does coming back the other way. Two closed rims pair and leave towards each other wherever
    /// they start ([`bridge::frames_round`]), which the flag says; otherwise each is read from its
    /// own start. A curve as the target is read at more where it needs more to stay on it.
    fn stations(&self, far: (&Body, usize, &Chain), count: usize) -> Result<(bool, [Vec<Frame>; 2])> {
        let (target, target_face, chain) = match self.near {
            Near::Chain(target, face, chain) => (target, face, chain),
            Near::Curve(curve) => return Ok((false, curve.frames(self, far, count)?)),
        };
        if let Some(round) = bridge::frames_round((target, target_face, chain), far, count)? {
            return Ok((true, round));
        }
        let (far_body, far_face, far_edges) = far;
        let mut near_frames = bridge::frames(target, target_face, chain, self.leave, count)?;
        let far_frames = bridge::frames(far_body, far_face, far_edges, self.leave * -1.0, count)?;
        // The two chains are sampled from their own starts: turn one round when that pairs the
        // stations better (a match is built station to station).
        let direct: f64 = near_frames.iter().zip(&far_frames).map(|(a, b)| a.p.dist(b.p)).sum();
        let reversed: f64 = near_frames.iter().zip(far_frames.iter().rev()).map(|(a, b)| a.p.dist(b.p)).sum();
        if reversed < direct {
            near_frames.reverse();
        }
        Ok((false, [near_frames, far_frames]))
    }

    /// The rebuilt face, a sheet of its own, with the kept side read along `far_edges` (a chain
    /// of edges of face `far_face` of `far_body`): the bridge station to station from the
    /// target's chain to that side, its free crowns chosen to stray least from the original
    /// surface, turned to the target's sense at the seam.
    fn rebuild(&self, far_body: &Body, far_face: usize, far_edges: &Chain) -> Result<Body> {
        let far = (far_body, far_face, far_edges);
        let (round, [near_frames, far_frames]) = self.stations(far, STATIONS)?;
        // The crown is the free knob: keep the one whose surface stays closest to the original.
        let mut best: Option<(f64, Body, [f64; 2])> = None;
        for crown_near in CROWNS {
            for crown_far in CROWNS {
                let made = bridge::bridge(&near_frames, &far_frames, [self.order, Continuity::G1], [crown_near, crown_far])?;
                let stray = deviation(&Patch::of(made.record(), 0)?, self.original)?;
                if best.as_ref().is_none_or(|(b, ..)| stray < *b) {
                    best = Some((stray, made, [crown_near, crown_far]));
                }
            }
        }
        let Some((_, made, crowns)) = best else {
            return Err(KernelError::Failed("match: no crown built a surface".into()));
        };
        // More stations of the same pairing: two rims that pair round through these and not
        // through more would be joined from their own starts, twisted.
        let closer = |count: usize| match self.stations(far, count)? {
            (same, frames) if same == round => Ok(frames),
            _ => Err(KernelError::Failed("match: the two rims pair another way through more stations".into())),
        };
        let made = match self.hold {
            Some(hold) => self.refined(made, crowns, (far_body, far_edges), hold, &closer)?,
            None => made,
        };
        // The rebuilt face takes the target's own sense at the seam.
        let made_record = made.record();
        let sense = if crate::surfaces::face_sides(made_record).first().copied().unwrap_or(true) { 1.0 } else { -1.0 };
        let turn = Patch::of(made_record, 0)?.normal_near(self.mid).is_some_and(|(m, _)| (self.opposes)(m * sense));
        let kept = crate::surfaces::Parts::of(made_record, &[(0, turn)])?.canonical()?;
        crate::surfaces::surface_body(&kept.brep)
    }

    /// `made`, the rebuilt surface of `crowns`, its kept side within `hold` of the edges it was
    /// read on (`far`: the body and the chain), so that the faces sharing them can be sewn to it:
    /// a side through 33 stations is a cubic between them, as near a curved edge as its spans are
    /// short, so it is built again through twice as many until it runs that near. `closer` gives the
    /// stations, that many, paired as `made`'s are. Where it never does ([`MOST_STATIONS`]: an edge
    /// with a corner in it) or more stations cannot be read or built, the kernel failing inside too,
    /// `made` as it is: the sheet's sewing then finds what stays joined. Only a stop is an error.
    fn refined(&self, made: Body, crowns: [f64; 2], far: (&Body, &Chain), hold: f64, closer: Closer<'_>) -> Result<Body> {
        let (far_body, far_edges) = far;
        match bridge::far_gap(&made, far_body, far_edges, STATIONS) {
            Ok(gap) if gap > hold => {}
            Err(e) if crate::match_sheet::ends(&e) => return Err(e),
            _ => return Ok(made),
        }
        let mut stations = STATIONS;
        while stations < MOST_STATIONS {
            stations = 2 * stations - 1;
            let finer = closer(stations).and_then(|[near_frames, far_frames]| {
                let made = bridge::bridge(&near_frames, &far_frames, [self.order, Continuity::G1], crowns)?;
                let gap = bridge::far_gap(&made, far_body, far_edges, stations)?;
                Ok((made, gap))
            });
            match finer {
                Ok((finer, gap)) if gap <= hold => return Ok(finer),
                Ok(_) => {}
                Err(e) if crate::match_sheet::ends(&e) => return Err(e),
                Err(_) => return Ok(made),
            }
        }
        Ok(made)
    }
}

/// The kept side `far` of face `face` of `body` read whole (#34302): the face untrimmed to its
/// span ([`crate::surface_untrim::untrim`], the Untrim command's own machinery), so its boundary
/// runs along the surface's parameter lines, and that sheet's edges along the side `far` of the
/// face's parameter box `patch` ([`side_edges`]), which must run from one corner of that side to
/// the other. The kept side is then the surface's own parameter line, which holds the face's
/// edges along it where they were, and a match read along it builds over the whole box. Refused
/// where the untrimmed sheet's edge along that side does not run between the side's two corners
/// (each end on the kept side and one lateral side, the two ends on different ones, [`sides_at`]
/// within twice the larger of the edges' tolerance and `tol`): its span is then not that box.
fn kept_side_whole(body: &Body, face: usize, patch: &Patch, far: Side, tol: f64) -> Result<(Body, Chain)> {
    let side = crate::surface_untrim::untrim(body, face, crate::surface_untrim::UntrimHoles::All, crate::surface_untrim::UntrimOuter::Span, false)?;
    let r = side.record();
    let edges = side_edges(r, 0, patch, far, tol)?;
    let poly = chain_polyline(r, &edges)?;
    let reach = 2.0 * edges.iter().filter_map(|(e, _)| r.edges.get(*e)).fold(tol, |m, e| m.max(e.tolerance));
    let (Some(&a), Some(&z)) = (poly.first(), poly.last()) else {
        return Err(KernelError::Failed("match: the kept side has no points".into()));
    };
    // The lateral side whose corner with the kept side an end lies at ([`sides_at`]: on both).
    let corner = |p: Vec3| {
        let sides = patch.parameters(p).map(|uv| sides_at(patch, uv, reach)).unwrap_or_default();
        match sides.as_slice() {
            [x, y] if *x == far => Some(*y),
            [x, y] if *y == far => Some(*x),
            _ => None,
        }
    };
    match (corner(a), corner(z)) {
        (Some(x), Some(y)) if x != y => Ok((side, edges)),
        _ => Err(KernelError::Failed("match: the untrimmed face does not span the kept side".into())),
    }
}

/// A point of the kept side's own edges `far` (edges of `body`): the middle of the longest of
/// them, as [`Body::edges`] measures each (its exact midpoint and length). It lies on the rebuilt
/// face's kept boundary and in the region of it the face keeps, where the middle of the whole
/// side may not (a notch in the kept side may cut it away).
fn kept_point(body: &Body, far: &[usize]) -> Result<Vec3> {
    let mut best: Option<crate::body::EdgeInfo> = None;
    for e in body.edges(body.size() * 1e-2)? {
        if far.contains(&e.index) && best.as_ref().is_none_or(|b| e.length > b.length) {
            best = Some(e);
        }
    }
    best.map(|e| e.mid).ok_or_else(|| KernelError::Invalid("the face has no edges along the boundary a match would keep".into()))
}

/// `sheet`, the rebuilt face, with the holes of face `face` of `record` carried onto it: every
/// edge loop of the face but its outer one (the loop that holds `far`, the edges along the
/// boundary a match keeps) is dropped square onto the rebuilt surface, each point to its foot there, and the
/// surface is cut along those loops, keeping the region at `outside` (a point of the kept far
/// boundary's edges, which no hole touches: a loop that touched the outer boundary would be part
/// of it).
/// A hole is a feature placed in space, and a match moves the surface as little as its
/// conditions allow, so a hole stays where it was and keeps its size where the surface stays
/// near the original — what cutting it again after the match gives.
///
/// A face without holes gives `sheet` back as it is. A hole that does not come out a hole of the
/// rebuilt face — it crosses the rebuilt boundary (the moved side pulled in over it), lands off
/// the surface, or runs into another hole — is refused with that reason, never dropped.
fn keep_holes(record: &b::Brep, face: usize, far: &[usize], sheet: Body, outside: Vec3) -> Result<Body> {
    let f = record.faces.get(face).ok_or_else(|| KernelError::Invalid(format!("no face {face}")))?;
    let holds_far = |edges: &[b::OrientedEdge]| edges.iter().any(|u| far.contains(&(u.edge as usize)));
    let holes = f
        .loops
        .iter()
        .filter_map(|l| match l {
            b::Loop::Edges { edges } if !holds_far(edges.as_slice()) => Some(edges),
            _ => None,
        })
        .map(|edges| loop_curves(record, edges, "the face's holes"))
        .collect::<Result<Vec<_>>>()?;
    if holes.is_empty() {
        return Ok(sheet);
    }
    let cut = crate::surface_trim::trim_dropped_curves("match", &sheet, &holes, &[outside], hole_refusal)?;
    let r = cut.record();
    let edge_loops = |f: &b::Face| f.loops.iter().filter(|l| matches!(l, b::Loop::Edges { .. })).count();
    match r.faces.as_slice() {
        [one] if edge_loops(one) == holes.len() + 1 => Ok(cut),
        _ => Err(holes_do_not_fit()),
    }
}

/// The refusal of a hole a match cannot keep, with the reason: every such refusal reads "a hole
/// of the face does not fit on the matched surface", then why.
fn hole_does_not_fit(why: &str) -> KernelError {
    does_not_fit("a hole of the face", why)
}

/// The refusal of a part of the face a match cannot keep (`what`: a hole, a trim along a side),
/// with the reason: "… does not fit on the matched surface", then why, then what to do.
fn does_not_fit(what: &str, why: &str) -> KernelError {
    KernelError::Invalid(format!(
        "{what} does not fit on the matched surface: {why}. Remove it with Untrim before the match, or cut it again after it"
    ))
}

/// A run of a face's outer loop a match carries ([`side_trims`]): its edges as the loop runs
/// them, whether it leaves the kept side between that side's corners (the kept side's edges
/// then stop short of a corner, or break, there), and its kind.
#[derive(Clone)]
struct Run {
    edges: Vec<b::OrientedEdge>,
    leaves_kept: bool,
    kind: Kind,
}

/// What a carried run cuts, by the sides its two ends lie on (the kept side's corners count as
/// on it). Main carried only the first (#34649), and kept or refused it; the others (#34302) are
/// kept where they can be and otherwise named in a warning of main's result, which lost them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A notch in a lateral side: both ends on it, between its corners.
    Lateral,
    /// A corner cut at the kept side: one end on it between its corners, the other on a lateral
    /// side.
    CornerCut,
    /// A notch in the kept side: both ends on it.
    KeptNotch,
    /// A cut from a corner of the kept side into the lateral side there.
    FromCorner,
}

/// The runs of a face's outer loop ([`side_trims`]): those a match carries, and whether a run it
/// does not carry leaves the kept side between its corners (the lateral side the match rebuilds
/// then starts at the kept edges' end: a tapered sheet's slanted side, read as on main).
struct Runs {
    carried: Vec<Run>,
    kept_side_rebuilt: bool,
}

/// The runs of the outer loop of face `face` of `record`: `patch` is the face read as a tensor
/// patch, `near` the side that moves (so its opposite is the side kept, `far` the edges along
/// it, the two others the sides rebuilt between them).
///
/// The outer loop (the one that holds `far`) is split into runs: maximal chains of edges whose
/// middle lies on no side of the face's parameter rectangle, at modelling tolerance
/// ([`sides_at`]: the middle's foot on the surface within `reach` of a side, `reach` twice the
/// larger of the edge's own tolerance and `tol`, the body's accuracy; an edge is held within its
/// tolerance of the face's boundary, so its middle is within that of a side and its foot within
/// twice that; a notch shallower than that is no notch at that tolerance). A run starts and ends
/// on that rectangle's boundary, and is read by the sides its two ends lie on alone
/// ([`carried_ends`]): one that keeps clear of the moved side, with both ends on one side or one
/// of them on the kept side, cuts off a region along the kept side or one lateral side (a notch,
/// a bite, a corner cut at the kept side, a notch in the kept side), and is carried. Any other
/// run belongs to the boundary the match replaces or rebuilds, as before: an end on the moved
/// side (a notch in the moved side, a slanted or curved moved side, a corner cut at its end, a
/// taper into its corner: the target takes its place), or ends on the two lateral sides. An
/// edge that cannot be read is read as along a side, so it starts no run (main's path:
/// [`side_edges`] skips it the same way).
fn side_trims(record: &b::Brep, face: usize, patch: &Patch, near: Side, far: &[usize], tol: f64) -> Runs {
    let mut out = Runs { carried: Vec::new(), kept_side_rebuilt: false };
    let Some(f) = record.faces.get(face) else { return out };
    let holds_far = |edges: &[b::OrientedEdge]| edges.iter().any(|u| far.contains(&(u.edge as usize)));
    let Some(outer) = f.loops.iter().find_map(|l| match l {
        b::Loop::Edges { edges } if holds_far(edges.as_slice()) => Some(edges.as_slice()),
        _ => None,
    }) else {
        return out;
    };
    // How near a side an edge's points must drop to be on it.
    let reach = |u: &b::OrientedEdge| 2.0 * record.edges.get(u.edge as usize).map_or(tol, |e| e.tolerance.max(tol));
    // The sides a point of edge use `u` drops onto.
    let sides_of = |p: Vec3, u: &b::OrientedEdge| match patch.parameters(p) {
        Some(uv) => sides_at(patch, uv, reach(u)),
        None => Vec::new(),
    };
    // Whether an edge runs along a side: its middle on one.
    let along_a_side = |u: &b::OrientedEdge| {
        let Some(e) = record.edges.get(u.edge as usize) else { return true };
        let Ok(c) = ExactCurve::read(e.parameters()) else { return true };
        let Some(mid) = c.point(0.5 * (e.interval[0] + e.interval[1])) else { return true };
        !sides_of(mid, u).is_empty()
    };
    let along: Vec<bool> = outer.iter().map(along_a_side).collect();
    // Start just after an edge along a side (the loop holds the kept side's), so no run is split
    // where the loop closes.
    let Some(first) = along.iter().position(|a| *a) else {
        return out;
    };
    let kept = near.opposite();
    let mut run: Vec<b::OrientedEdge> = Vec::new();
    for k in 1..=outer.len() {
        let i = (first + k) % outer.len();
        let (Some(u), Some(&is_side)) = (outer.get(i), along.get(i)) else { continue };
        if !is_side {
            run.push(u.clone());
            continue;
        }
        let done = std::mem::take(&mut run);
        let (Ok(Some([a, z])), Some(head), Some(tail)) = (run_ends(record, &done), done.first(), done.last()) else { continue };
        let (at_a, at_z) = (sides_of(a, head), sides_of(z, tail));
        let leaves_kept = on_only(&at_a, kept) || on_only(&at_z, kept);
        if carried_ends(&at_a, &at_z, kept) {
            let lateral = Side::ALL.into_iter().any(|s| s != kept && s != near && on_only(&at_a, s) && on_only(&at_z, s));
            let kind = if lateral {
                Kind::Lateral
            } else if at_a.contains(&kept) && at_z.contains(&kept) {
                Kind::KeptNotch
            } else if leaves_kept {
                Kind::CornerCut
            } else {
                Kind::FromCorner
            };
            out.carried.push(Run { edges: done, leaves_kept, kind });
        } else if leaves_kept {
            out.kept_side_rebuilt = true;
        }
    }
    out
}

/// Whether a run whose ends lie on the sides `a` and `z` (of a face's parameter rectangle, or of
/// the rebuilt surface's) cuts off a region a match keeps, the side `kept` kept and its opposite
/// moved: neither end off the boundary or on the moved side (its corners included), and the two
/// ends on one side together, or one of them on the kept side. The kept side's corners are kept
/// exactly, so an end there counts as on it. The same rule says which runs a match carries
/// ([`side_trims`]) and whether the rebuilt surface still runs through a carried run's ends
/// ([`keep_side_trims`]).
fn carried_ends(a: &[Side], z: &[Side], kept: Side) -> bool {
    let moved = kept.opposite();
    let lands = |s: &[Side]| !s.is_empty() && !s.contains(&moved);
    lands(a) && lands(z) && (a.contains(&kept) || z.contains(&kept) || a.iter().any(|s| z.contains(s)))
}

/// Whether a point on the sides `sides` lies on side `s` between its corners: on it and no other.
fn on_only(sides: &[Side], s: Side) -> bool {
    sides.contains(&s) && sides.iter().all(|o| *o == s)
}

/// The two ends of a run of edge uses of `record`: where its first starts and its last ends.
fn run_ends(record: &b::Brep, run: &[b::OrientedEdge]) -> Result<Option<[Vec3; 2]>> {
    let (Some(head), Some(tail)) = (run.first(), run.last()) else { return Ok(None) };
    let ([a, _], [_, z]) = (use_ends(record, head)?, use_ends(record, tail)?);
    Ok(Some([a, z]))
}

/// The two ends of edge use `u` of `record`, in the order the loop runs it.
fn use_ends(record: &b::Brep, u: &b::OrientedEdge) -> Result<[Vec3; 2]> {
    let e = record.edges.get(u.edge as usize).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
    let c = ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("match: {err}")))?;
    let [t0, t1] = e.interval;
    let (a, z) = if u.forward { (t0, t1) } else { (t1, t0) };
    match (c.point(a), c.point(z)) {
        (Some(a), Some(z)) => Ok([a, z]),
        _ => Err(KernelError::Failed("match: an edge has no point at its end".into())),
    }
}

/// `sheet`, the rebuilt face with its holes (`rebuilt`: its surface over the whole box, before
/// any cut), cut again along each of `trims` (runs of edges of `record`, [`side_trims`]): each
/// run dropped square onto the rebuilt surface, each point to its foot there, as a hole is
/// ([`keep_holes`]), and the surface cut along it, keeping the region at `outside` (a point of
/// the kept boundary's own edges, which no such run touches). The rebuilt surface's kept side is
/// the one whose middle is nearest `far_mid`, the middle of the face's own kept side. A trim is
/// a feature placed in space beside the side it is cut into, so it is kept where the rebuilt
/// surface's boundary still runs through both its ends: each end's foot on the rebuilt surface
/// is a true foot (the end lies off it along its normal, not beyond its boundary) and lies on
/// that boundary, by the rule that chose the run ([`carried_ends`]: not on the moved side or its
/// corners, the two ends on one side or one on the kept side), all within the cut's tolerance.
/// Where the rebuilt side has moved at an end, the trim has no place on the matched surface and
/// is refused with that reason, never dropped; so is one that runs into a hole or another trim
/// once dropped (the face would not keep its loops). No trims gives `sheet` back as it is.
fn keep_side_trims(record: &b::Brep, trims: &[Vec<b::OrientedEdge>], rebuilt: &Patch, sheet: Body, far_mid: Vec3, outside: Vec3) -> Result<Body> {
    if trims.is_empty() {
        return Ok(sheet);
    }
    let tol = crate::smlib_sweeps::curve_tolerance(&sheet);
    // The rebuilt surface's own sides: the kept one is the side through `far_mid`, the moved one
    // opposite it, and the two others are the lateral sides it rebuilt.
    let mut kept: Option<(f64, Side)> = None;
    for s in Side::ALL {
        let d = rebuilt.at(s, 0.5)?.dist(far_mid);
        if kept.is_none_or(|(b, _)| d < b) {
            kept = Some((d, s));
        }
    }
    let Some((_, kept)) = kept else {
        return Err(KernelError::Failed("match: the rebuilt surface has no sides".into()));
    };
    for run in trims {
        let Some([a, z]) = run_ends(record, run)? else { continue };
        if !carried_ends(&foot_sides(rebuilt, a, tol), &foot_sides(rebuilt, z, tol), kept) {
            return Err(side_trim_does_not_fit("the rebuilt side no longer runs through its ends"));
        }
    }
    let chains = trims.iter().map(|run| loop_curves(record, run, "the trims along the face's sides")).collect::<Result<Vec<_>>>()?;
    let edge_loops = |f: &b::Face| f.loops.iter().filter(|l| matches!(l, b::Loop::Edges { .. })).count();
    let loops = match sheet.record().faces.as_slice() {
        [one] => edge_loops(one),
        _ => return Err(KernelError::Failed("match: the rebuilt surface is not one face".into())),
    };
    let cut = crate::surface_trim::trim_dropped_curves("match", &sheet, &chains, &[outside], side_trim_refusal)?;
    match cut.record().faces.as_slice() {
        [one] if edge_loops(one) == loops => Ok(cut),
        _ => Err(side_trims_run_into()),
    }
}

/// The sides of `made` (a surface over its whole parameter box) that `p` drops onto: none
/// unless the point its projection lands on is a true foot (solidcore's `is_foot`: p off the
/// surface along the normal there, sideways within `tol`; a point beyond the box projects onto
/// its boundary with a sideways offset), else [`sides_at`] that point within `tol` (two at a
/// corner, none inside).
fn foot_sides(made: &Patch, p: Vec3, tol: f64) -> Vec<Side> {
    let Some(uv) = made.parameters(p) else { return Vec::new() };
    if made.surface.is_foot(uv, p, tol) != Some(true) {
        return Vec::new();
    }
    sides_at(made, uv, tol)
}

/// The sides of `patch`'s parameter rectangle the surface point at `uv` lies on, in space: each
/// side whose point at `uv`'s own parameter along it is within `reach` of it.
fn sides_at(patch: &Patch, uv: [f64; 2], reach: f64) -> Vec<Side> {
    let Some(q) = patch.surface.point(uv) else { return Vec::new() };
    Side::ALL
        .into_iter()
        .filter(|s| {
            let (fixed, _) = s.fixed_and_along(patch.ranges[0], patch.ranges[1]);
            let on = if s.is_u() { [fixed, uv[1]] } else { [uv[0], fixed] };
            patch.surface.point(on).is_some_and(|e| e.dist(q) <= reach)
        })
        .collect()
}

/// The refusal of a trim along a side that a match cannot keep, with the reason.
fn side_trim_does_not_fit(why: &str) -> KernelError {
    does_not_fit("a trim along a side of the face", why)
}

/// The refusal of trims along the sides that do not come out trims of the rebuilt face: once
/// dropped, one runs into a hole of the face or into another.
fn side_trims_run_into() -> KernelError {
    side_trim_does_not_fit("dropped onto it, it runs into a hole of the face or another trim")
}

/// A refusal of the cut that carries the trims along the sides, in the match's words (as
/// [`hole_refusal`] words the holes').
fn side_trim_refusal(e: solidcraft_smlib::Error) -> KernelError {
    match e {
        solidcraft_smlib::Error::Refused(solidcore_ops::Error::CurveDoesNotCut) => {
            side_trim_does_not_fit("dropped onto it, it no longer runs from the surface's boundary back to it")
        }
        solidcraft_smlib::Error::Refused(solidcore_ops::Error::Unsupported(why)) => side_trim_does_not_fit(why),
        e => crate::smlib_error("SMLib match: keeping the trims along the face's sides", e),
    }
}

/// The refusal of a hole that does not come out a hole of the rebuilt face: it crosses the
/// rebuilt boundary or runs into another hole.
fn holes_do_not_fit() -> KernelError {
    hole_does_not_fit("dropped onto it, it crosses the surface's boundary or another hole")
}

/// A refusal of the cut that carries the holes, in the match's words: a hole that does not cut
/// the rebuilt surface into a region of its own, and solidcore's own reason for one it cannot
/// drop (a curve that lands on no face: a hole lying, in part or whole, beyond the rebuilt face).
fn hole_refusal(e: solidcraft_smlib::Error) -> KernelError {
    match e {
        solidcraft_smlib::Error::Refused(solidcore_ops::Error::CurveDoesNotCut) => holes_do_not_fit(),
        solidcraft_smlib::Error::Refused(solidcore_ops::Error::Unsupported(why)) => hole_does_not_fit(why),
        e => crate::smlib_error("SMLib match: keeping the face's holes", e),
    }
}

/// An edge loop (or a run of one) of `record` as SMLib curves running head to tail along it, one
/// curve for each edge (`what` names them in the refusal of too many), exactly over its interval ([`crate::smlib_sweeps::edge_curve`]), so the cut gives the
/// hole back with the edges it had (an edge given as its pieces would come back as one edge a
/// piece); turned round where the loop runs against the edge. A traced intersection curve is read
/// along its leader, the curve its record holds within the edge's own tolerance of it, on the
/// same parameter.
pub(crate) fn loop_curves(record: &b::Brep, edges: &[b::OrientedEdge], what: &str) -> Result<Vec<Curve>> {
    let mut out = Vec::new();
    for u in edges {
        let e = record.edges.get(u.edge as usize).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
        let c = match e.parameters() {
            b::Curve::SurfaceIntersection { leader, .. } => leader.as_ref(),
            c => c,
        };
        let curve = crate::smlib_sweeps::edge_curve(c, e.interval)?;
        out.push(if u.forward { curve } else { reversed(curve) });
        if out.len() > crate::splitface::MAX_SEGMENTS {
            return Err(KernelError::Invalid(format!(
                "not supported yet: {what} have more than {} edges for a match to cut again",
                crate::splitface::MAX_SEGMENTS
            )));
        }
    }
    Ok(out)
}

/// `c` run the other way: a line's ends swapped, a NURBS's points in reverse on its knots
/// reversed by solidcore (`fit_projection::reversed_metadata`: the knot domain reflected, every
/// spacing kept exactly), an arc about the opposite axis.
fn reversed(c: Curve) -> Curve {
    match c {
        Curve::Line { start, end } => Curve::Line { start: end, end: start },
        Curve::Nurbs { degree, points, knots } => {
            let weights: Vec<f64> = points.iter().map(|p| p[3]).collect();
            let (knots, _) = solidcore_ops::fit_projection::reversed_metadata(&knots, &weights);
            Curve::Nurbs { degree, points: points.into_iter().rev().collect(), knots }
        }
        // The same points about the opposite axis are at the opposite angles.
        Curve::Arc { center, axis, reference, radius, start, end } => {
            Curve::Arc { center, axis: axis.map(|a| -a), reference, radius, start: -end, end: -start }
        }
    }
}

/// How well the rebuilt surface `made` meets `target` along the chain picked by `target_pick`:
/// the worst distance from the seam to that chain, the worst angle between the two surfaces'
/// normals across it (degrees), and the highest continuity the seam holds
/// ([`Continuity::G0`] when even the normals disagree).
pub fn seam_continuity(made: &Body, target: &Body, target_pick: &[Vec3]) -> Result<(f64, f64, Continuity)> {
    made.require_brep("match")?;
    target.require_brep("match")?;
    let (record, target_record) = (made.record(), target.record());
    let chain = bridge::chain(target, target_pick)?;
    let poly = chain_polyline(target_record, &chain)?;
    // The face whose boundary runs along the chain: the one nearest it, so that a body that has
    // not been matched yet — where the seam is still some way off — can be measured too.
    let mid = chain_mid(&poly)?;
    let face = (0..record.faces.len())
        .filter_map(|f| Patch::of(record, f).ok().and_then(|p| p.normal_near(mid).map(|(_, d)| (d, p))))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p)
        .ok_or_else(|| KernelError::Failed("match: the body has no faces".into()))?;
    let near = nearest_side(&face, &poly)?;
    let far = near.opposite();
    let leave = (face.at(far, 0.5)? - mid)
        .normalized()
        .ok_or_else(|| KernelError::Invalid("the seam and the far boundary coincide: there is nothing to measure".into()))?;
    let candidates = support_faces(target, &chain, &poly, leave)?;
    let Some(&(target_face, _)) = candidates.first() else {
        return Err(KernelError::Invalid("no face of the target holds the picked edges".into()));
    };
    let target_patch = Patch::of(target_record, target_face)?;
    let frames = bridge::frames(target, target_face, &chain, leave, STATIONS)?;
    let size = target.size();
    let (mut gap, mut deg, mut curv, mut bend) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for i in 0..STATIONS {
        let t = i as f64 / (STATIONS - 1) as f64;
        let p = face.at(near, t)?;
        gap = gap.max(chain_distance(&poly, p));
        // What the target says there, and what the rebuilt surface actually does there.
        let Some(frame) = frames.iter().min_by(|a, b| a.p.dist(p).total_cmp(&b.p.dist(p))) else {
            return Err(KernelError::Failed("match: the target has no frames".into()));
        };
        let (_, t_made, bend_made, change_made) = face.seam_shape(near, t)?;
        if let (Some((n_made, _)), Some((n_target, _))) = (face.normal_near(p), target_patch.normal_near(p)) {
            deg = deg.max(angle_deg(n_made, n_target));
        }
        let scale = frame.bend.len().max(bend_made.len()).max(1.0 / size);
        curv = curv.max((bend_made - frame.bend).len() / scale);
        // The change of curvature is what a surface can hold: only its normal part counts, and it
        // turns round with the direction of travel.
        let change = if t_made.dot(frame.leave) < 0.0 { change_made * -1.0 } else { change_made };
        let scale3 = frame.bend_change.len().max(change.len()).max(scale / size);
        bend = bend.max((change - frame.bend_change).len() / scale3);
    }
    let mut order = Continuity::G0;
    if deg <= G1_DEG {
        order = Continuity::G1;
        if curv <= G2_REL {
            order = Continuity::G2;
            if bend <= G3_REL {
                order = Continuity::G3;
            }
        }
    }
    Ok((gap, deg, order))
}

/// Which side of a face's parameter rectangle a boundary runs along: the match reads its face as
/// a tensor patch, so its four sides are its own parameter lines.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    /// The `u = u0` side (its points run along `v`).
    U0,
    /// The `u = u1` side.
    U1,
    /// The `v = v0` side (its points run along `u`).
    V0,
    /// The `v = v1` side.
    V1,
}

impl Side {
    /// The four sides, in a fixed order.
    const ALL: [Side; 4] = [Side::U0, Side::U1, Side::V0, Side::V1];

    /// The side opposite this one: what a match keeps when this one moves.
    fn opposite(self) -> Side {
        match self {
            Side::U0 => Side::U1,
            Side::U1 => Side::U0,
            Side::V0 => Side::V1,
            Side::V1 => Side::V0,
        }
    }

    /// Whether this side pins `u` (its points run along `v`).
    fn is_u(self) -> bool {
        matches!(self, Side::U0 | Side::U1)
    }

    /// The value this side pins, and the range the side runs over.
    fn fixed_and_along(self, u: (f64, f64), v: (f64, f64)) -> (f64, (f64, f64)) {
        match self {
            Side::U0 => (u.0, v),
            Side::U1 => (u.1, v),
            Side::V0 => (v.0, u),
            Side::V1 => (v.1, u),
        }
    }

    /// The point at the normalized station `t` along the side.
    fn at(surf: &ExactSurface, ranges: &[(f64, f64); 2], side: Side, t: f64) -> Result<Vec3> {
        let (u, v) = (ranges[0], ranges[1]);
        let (fixed, along) = side.fixed_and_along(u, v);
        let t = along.0 + (along.1 - along.0) * t.clamp(0.0, 1.0);
        surf.point(if side.is_u() { [fixed, t] } else { [t, fixed] }).ok_or_else(|| KernelError::Failed("match: a side has no point there".into()))
    }
}

/// A face read as a tensor patch: its record surface and its parameter box.
struct Patch {
    surface: ExactSurface,
    ranges: [(f64, f64); 2],
}

impl Patch {
    fn of(r: &b::Brep, face: usize) -> Result<Patch> {
        let f = r.faces.get(face).ok_or_else(|| KernelError::Invalid(format!("no face {face}")))?;
        let surface = ExactSurface::new(f.parameters()).map_err(|e| KernelError::Failed(format!("match: face {face}: {e}")))?;
        let [[u0, u1], [v0, v1]] = f.domain;
        Ok(Patch { surface, ranges: [(u0, u1), (v0, v1)] })
    }

    fn at(&self, side: Side, t: f64) -> Result<Vec3> {
        Side::at(&self.surface, &self.ranges, side, t)
    }

    /// The surface's unit normal at the point nearest `p`, and how far `p` is from that point.
    fn normal_near(&self, p: Vec3) -> Option<(Vec3, f64)> {
        let uv = self.surface.project(p, None, f64::INFINITY)?;
        let (q, su, sv) = self.surface.derivs(uv[0], uv[1])?;
        Some((su.cross(sv).normalized()?, q.dist(p)))
    }

    /// The parameters of the point nearest `p`.
    fn parameters(&self, p: Vec3) -> Option<[f64; 2]> {
        self.surface.project(p, None, f64::INFINITY)
    }

    /// The shape of the surface along its cross direction at the station `t`, read inwards from
    /// the boundary `near` over five one-sided samples: the point, the unit tangent, the
    /// curvature vector and the change of that curvature. The same finite difference
    /// [`crate::bridge::frames`] reads a support surface with, so that a rebuilt seam can be
    /// compared with what it matched.
    fn seam_shape(&self, near: Side, t: f64) -> Result<(Vec3, Vec3, Vec3, Vec3)> {
        let ranges = self.ranges;
        let (station, cross, at_start) = if near.is_u() {
            (ranges[1].0 + (ranges[1].1 - ranges[1].0) * t, ranges[0], near == Side::U0)
        } else {
            (ranges[0].0 + (ranges[0].1 - ranges[0].0) * t, ranges[1], near == Side::V0)
        };
        let span = (cross.1 - cross.0).abs().max(1e-12);
        let h = span * 1e-3;
        let c0 = if at_start { cross.0 } else { cross.1 };
        let sgn = if at_start { 1.0 } else { -1.0 };
        let at = |x: f64| self.surface.point(if near.is_u() { [x, station] } else { [station, x] });
        let q: Vec<Vec3> =
            (0..5).map(|k| at(c0 + sgn * k as f64 * h)).collect::<Option<_>>().ok_or_else(|| KernelError::Failed("match: seam samples".into()))?;
        let (Some(&q0), Some(&q1), Some(&q2), Some(&q3), Some(&q4)) = (q.first(), q.get(1), q.get(2), q.get(3), q.get(4)) else {
            return Err(KernelError::Failed("match: seam samples".into()));
        };
        let d1 = (q0 * -25.0 + q1 * 48.0 + q2 * -36.0 + q3 * 16.0 + q4 * -3.0) * (sgn / (12.0 * h));
        let d2 = (q0 * 35.0 + q1 * -104.0 + q2 * 114.0 + q3 * -56.0 + q4 * 11.0) * (1.0 / (12.0 * h * h));
        let d3 = (q0 * -5.0 + q1 * 18.0 + q2 * -24.0 + q3 * 14.0 + q4 * -3.0) * (sgn / (2.0 * h * h * h));
        let (t, bend, change) = shape(d1, d2, d3)?;
        Ok((q0, t, bend, change))
    }
}

/// The distances of a body's faces, as trimmed, from a point, by face: those within the reach.
type Trimmed<'a> = &'a dyn Fn(Vec3) -> Result<Vec<(usize, f64)>>;

/// The face of `body` the picks lie on: they must all pick the same one, each within `reach`
/// of its surface (a pick is a point the caller clicked). A pick takes the face whose surface is
/// nearest it, or, of a sheet's several faces, one that as `trimmed` is nearer it than that face is:
/// surfaces alone can't tell two faces on one plane or one cylinder apart. Picks that then lie on
/// different faces, but have one nearest surface, take that surface's face. Without `trimmed` the
/// surfaces alone say it, the first face of those that tie, as up to 0.74.0. With the face comes a
/// note where those distances failed and another face's surface is as near a pick.
fn face_near(body: &Body, picks: &[Vec3], reach: f64, trimmed: Option<Trimmed<'_>>) -> Result<(usize, Option<String>)> {
    let r = body.record();
    if picks.is_empty() || picks.len() > MAX_PICKS || picks.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid(format!("pick 1 to {MAX_PICKS} points on the face to match")));
    }
    let one = |hits: &[usize]| hits.first().copied().filter(|f| hits.iter().all(|h| h == f));
    let (mut surfaces, mut faces) = (Vec::with_capacity(picks.len()), Vec::with_capacity(picks.len()));
    let mut unsure = None;
    for p in picks {
        let near: Vec<(f64, usize)> =
            (0..r.faces.len()).filter_map(|f| Patch::of(r, f).ok().and_then(|x| x.normal_near(*p)).map(|(_, d)| (d, f))).collect();
        let (d, hit) = near
            .iter()
            .copied()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(d, _)| *d <= reach)
            .ok_or_else(|| KernelError::Invalid(format!("no face of the body passes through {p}")))?;
        surfaces.push(hit);
        let distances = trimmed.filter(|_| r.faces.len() > 1).map(|t| t(*p));
        faces.push(match distances {
            None => hit,
            Some(Ok(distances)) => trimmed_nearer(&distances, hit, body.tolerance()),
            Some(Err(e)) if crate::match_sheet::ends(&e) => return Err(e),
            Some(Err(e)) => {
                if near.iter().any(|(other, f)| *f != hit && *other <= d + body.tolerance()) {
                    unsure = Some(format!(
                        "which of the body's faces on one surface was picked could not be told ({}): the one rebuilt may be another",
                        reason(&e)
                    ));
                }
                hit
            }
        });
    }
    let face =
        one(&faces).or_else(|| one(&surfaces)).ok_or_else(|| KernelError::Invalid("the picks are on different faces: match one face".into()))?;
    Ok((face, unsure))
}

/// The face nearest by `distances` (of faces as trimmed), where it is nearer than the face `hit` by
/// more than `tol`; else `hit`.
fn trimmed_nearer(distances: &[(usize, f64)], hit: usize, tol: f64) -> usize {
    let own = distances.iter().find(|(f, _)| *f == hit).map_or(f64::INFINITY, |(_, d)| *d);
    let best = distances.iter().min_by(|a, b| a.1.total_cmp(&b.1));
    best.filter(|(_, d)| d + tol < own).map_or(hit, |(f, _)| *f)
}

/// A chain of the record's edges as a polyline (each edge sampled the chain's way), for lengths
/// and distances.
fn chain_polyline(r: &b::Brep, chain: &Chain) -> Result<Vec<Vec3>> {
    if chain.is_empty() {
        return Err(KernelError::Invalid("the chain has no edges".into()));
    }
    let mut out = Vec::with_capacity(chain.len() * (PER_EDGE + 1));
    for &(e, forward) in chain {
        let edge = r.edges.get(e).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
        let c = ExactCurve::read(edge.parameters()).map_err(|err| KernelError::Failed(format!("match: {err}")))?;
        let [t0, t1] = edge.interval;
        let (a, z) = if forward { (t0, t1) } else { (t1, t0) };
        for k in 0..=PER_EDGE {
            out.push(c.point(a + (z - a) * k as f64 / PER_EDGE as f64).ok_or_else(|| KernelError::Failed("match: an edge has no point".into()))?);
        }
    }
    Ok(out)
}

/// The point at the middle of a polyline, by length.
fn chain_mid(poly: &[Vec3]) -> Result<Vec3> {
    let mut cum = Vec::with_capacity(poly.len());
    cum.push(0.0);
    for w in poly.windows(2) {
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
        let Some(last) = cum.last().copied() else { break };
        cum.push(last + a.dist(*b));
    }
    let total = cum.last().copied().unwrap_or(0.0);
    if !(total > 1e-9) || !total.is_finite() {
        return Err(KernelError::Invalid("the picked chain has no length".into()));
    }
    let half = total * 0.5;
    let hi = cum.partition_point(|x| *x < half).clamp(1, poly.len().saturating_sub(1));
    let (Some(a), Some(b), Some(&lo), Some(&up)) = (poly.get(hi - 1), poly.get(hi), cum.get(hi - 1), cum.get(hi)) else {
        return Err(KernelError::Failed("match: chain".into()));
    };
    let span = up - lo;
    let t = if span > 1e-12 { (half - lo) / span } else { 0.0 };
    Ok(*a + (*b - *a) * t)
}

/// How far `p` is from a polyline.
fn chain_distance(poly: &[Vec3], p: Vec3) -> f64 {
    let mut best = f64::INFINITY;
    for w in poly.windows(2) {
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
        let d = b.dist(*a);
        let t = if d > 1e-12 { ((p - *a).dot(*b - *a) / (d * d)).clamp(0.0, 1.0) } else { 0.0 };
        best = best.min(p.dist(*a + (*b - *a) * t));
    }
    best
}

/// The side of the face's own parameter rectangle the picked chain (as a polyline) sits nearest
/// and runs along (#34799).
fn nearest_side(face: &Patch, poly: &[Vec3]) -> Result<Side> {
    use solidcore_ops::eval_surface::{MatchSide, MatchSideError};

    match face.surface.match_side(face.ranges, poly) {
        Ok(MatchSide::U0) => Ok(Side::U0),
        Ok(MatchSide::U1) => Ok(Side::U1),
        Ok(MatchSide::V0) => Ok(Side::V0),
        Ok(MatchSide::V1) => Ok(Side::V1),
        Err(MatchSideError::DegenerateTarget) => Err(KernelError::Invalid("the picked chain has no length".into())),
        Err(MatchSideError::NoAlignedSide) => Err(KernelError::Invalid(
            "no side of the face runs along the picked target edges: pick target edges aligned with the side to move".into(),
        )),
        Err(MatchSideError::Ambiguous) => Err(KernelError::Invalid(
            "the picked target edges sit equally close to more than one side of the face: pick edges nearer the side to move".into(),
        )),
        Err(MatchSideError::Eval) => Err(KernelError::Failed("match: a side has no point there".into())),
    }
}

/// The face's own edges that run along a side of its parameter rectangle, chained head to tail.
/// A match keeps the far side's own edges, so they must be a chain that runs on.
fn side_edges(r: &b::Brep, face: usize, patch: &Patch, side: Side, tol: f64) -> Result<Chain> {
    let mut pool = side_pool(r, face, patch, side, tol)?;
    let ends = |e: usize| r.edges.get(e).map(|x| x.vertices).unwrap_or([u32::MAX; 2]);
    let first = pool.remove(0);
    let mut chain: Chain = vec![(first, true)];
    let [mut start, mut end] = ends(first);
    while let Some(k) = pool.iter().position(|e| ends(*e).contains(&end)) {
        let e = pool.remove(k);
        let [a, z] = ends(e);
        let forward = a == end;
        end = if forward { z } else { a };
        chain.push((e, forward));
    }
    while let Some(k) = pool.iter().position(|e| ends(*e).contains(&start)) {
        let e = pool.remove(k);
        let [a, z] = ends(e);
        let forward = z == start;
        start = if forward { a } else { z };
        chain.insert(0, (e, forward));
    }
    if !pool.is_empty() {
        return Err(KernelError::Invalid("the face's edges along that boundary do not run on from one another".into()));
    }
    Ok(chain)
}

/// The edges of the outer loop of face `face` of `r` (its first loop) that run along side `side`
/// of `patch` ([`side_pool`]). An edge of a hole lying along that side, within the side's band,
/// is the hole's still: the holes are found as the loops that hold none of these, and each is
/// carried ([`keep_holes`]), so none may count as the outer boundary.
fn outer_side_pool(r: &b::Brep, face: usize, patch: &Patch, side: Side, tol: f64) -> Result<Vec<usize>> {
    let f = r.faces.get(face).ok_or_else(|| KernelError::Invalid(format!("no face {face}")))?;
    let Some(b::Loop::Edges { edges: outer }) = f.loops.first() else {
        return Err(KernelError::Invalid("the face has no edge loop".into()));
    };
    let pool: Vec<usize> = side_pool(r, face, patch, side, tol)?.into_iter().filter(|e| outer.iter().any(|u| u.edge as usize == *e)).collect();
    if pool.is_empty() {
        return Err(KernelError::Invalid("the face has no edges along the boundary a match would keep".into()));
    }
    Ok(pool)
}

/// The face's own edges that run along a side of its parameter rectangle (each edge's middle on
/// the face's surface within `tol`, at that side's parameter within a thousandth of the side's
/// range), in loop order, unchained: [`side_edges`] chains them.
fn side_pool(r: &b::Brep, face: usize, patch: &Patch, side: Side, tol: f64) -> Result<Vec<usize>> {
    let (fixed, along) = side.fixed_and_along(patch.ranges[0], patch.ranges[1]);
    let band = (along.1 - along.0).abs().max(1e-12) * 1e-3;
    let f = r.faces.get(face).ok_or_else(|| KernelError::Invalid(format!("no face {face}")))?;
    let mut pool: Vec<usize> = Vec::new();
    for l in &f.loops {
        let b::Loop::Edges { edges } = l else { continue };
        for u in edges {
            let e = u.edge as usize;
            let Some(edge) = r.edges.get(e) else { continue };
            let Ok(c) = ExactCurve::read(edge.parameters()) else { continue };
            let Some(p) = c.point(0.5 * (edge.interval[0] + edge.interval[1])) else { continue };
            let Some(uv) = patch.parameters(p) else { continue };
            if patch.surface.point(uv).is_none_or(|q| q.dist(p) > tol) {
                continue;
            }
            let got = if side.is_u() { uv[0] } else { uv[1] };
            if (got - fixed).abs() <= band && !pool.contains(&e) {
                pool.push(e);
            }
        }
    }
    if pool.is_empty() {
        return Err(KernelError::Invalid("the face has no edges along the boundary a match would keep".into()));
    }
    Ok(pool)
}

/// The faces of `target` that bound every edge of the chain and whose tangent plane holds the
/// leave direction, best first: the face a match continues from, and the ones it might have been
/// read from.
fn support_faces(target: &Body, chain: &Chain, poly: &[Vec3], leave: Vec3) -> Result<Vec<(usize, f64)>> {
    let r = target.record();
    let mid = chain_mid(poly)?;
    let tol = target.size() * 1e-6 + 1e-9;
    let bounds = |f: usize, e: usize| r.edges.get(e).is_some_and(|x| x.uses.iter().any(|u| u.face as usize == f));
    let mut out: Vec<(usize, f64)> = Vec::new();
    for f in 0..r.faces.len() {
        if !chain.iter().all(|(e, _)| bounds(f, *e)) {
            continue;
        }
        let Some((n, d)) = Patch::of(r, f).ok().and_then(|p| p.normal_near(mid)) else { continue };
        if d > tol {
            continue;
        }
        let score = (leave - n * leave.dot(n)).len();
        if score.is_finite() && score >= 0.2 {
            out.push((f, score));
        }
    }
    if out.is_empty() {
        return Err(KernelError::Invalid(
            "no face of the target holds the picked edges in the direction the match leaves in: pick the chain of a face the surface can continue"
                .into(),
        ));
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(out)
}

/// The highest order the target itself holds along the chain: every face that meets those edges
/// and whose tangent plane holds the leave direction reads the chain's shape from its own
/// surface, and where two of them part company the target's own geometry jumps at the seam.
fn supply_order(target: &Body, candidates: &[(usize, f64)], chain: &Chain, leave: Vec3) -> Result<Continuity> {
    let Some(&(first, best)) = candidates.first() else {
        return Err(KernelError::Invalid("no face of the target holds the picked edges".into()));
    };
    let keep: Vec<usize> = candidates.iter().filter(|(_, s)| *s >= 0.5 * best).map(|(f, _)| *f).collect();
    let mut order = Continuity::G3;
    if keep.len() < 2 {
        return Ok(order);
    }
    let r = target.record();
    let size = target.size();
    let first_patch = Patch::of(r, first)?;
    let primary: Vec<Frame> = bridge::frames(target, first, chain, leave, STATIONS)?;
    for &other in keep.iter().skip(1) {
        // A face that cannot be read along the whole chain says nothing here: the face the match
        // is built on is the one that must be able to supply it.
        let Ok(other_frames) = bridge::frames(target, other, chain, leave, STATIONS) else { continue };
        let other_patch = Patch::of(r, other)?;
        let mut worst_deg = 0.0f64;
        let mut worst = 0.0f64;
        let mut worst_change = 0.0f64;
        for (a, b) in primary.iter().zip(&other_frames) {
            if let (Some((na, _)), Some((nb, _))) = (first_patch.normal_near(a.p), other_patch.normal_near(b.p)) {
                worst_deg = worst_deg.max(angle_deg(na, nb));
            }
            let scale = a.bend.len().max(b.bend.len()).max(1.0 / size);
            worst = worst.max((a.bend - b.bend).len() / scale);
            let scale3 = a.bend_change.len().max(b.bend_change.len()).max(scale / size);
            worst_change = worst_change.max((a.bend_change - b.bend_change).len() / scale3);
        }
        if worst_deg > SUPPLY_DEG {
            order = Continuity::G0;
        }
        if worst > SUPPLY_REL && order.conditions() > 1 {
            order = Continuity::G1;
        }
        if worst_change > SUPPLY_BEND_REL && order.conditions() > 2 {
            order = Continuity::G2;
        }
    }
    Ok(order)
}

/// The acute angle between two directions, in degrees. For two surfaces' normals this is the
/// angle between their tangent planes: a sheet has no inside, so which way a normal points says
/// nothing about whether the surfaces meet smoothly.
fn angle_deg(a: Vec3, b: Vec3) -> f64 {
    let d = a.dot(b) / (a.len() * b.len());
    if !d.is_finite() {
        return f64::NAN;
    }
    d.abs().clamp(0.0, 1.0).det_acos().to_degrees()
}

/// The geometric shape of a surface curve at a point from its first three derivatives along the
/// curve: the same statement [`crate::bridge`] makes of a support surface — the unit tangent, the
/// curvature vector, and the arclength derivative of that curvature vector.
fn shape(d1: Vec3, d2: Vec3, d3: Vec3) -> Result<(Vec3, Vec3, Vec3)> {
    let sigma = d1.len();
    if !(sigma > 1e-12) || !sigma.is_finite() {
        return Err(KernelError::Failed("match: the seam's cross-section does not move".into()));
    }
    let t = d1 * (1.0 / sigma);
    let tp = d2 * (1.0 / sigma) - d1 * (d1.dot(d2) / (sigma * sigma * sigma));
    let nn = d2 - t * d2.dot(t);
    let np = d3 - t * d3.dot(t) - tp * d2.dot(t) - t * d2.dot(tp);
    let kappa = np * (sigma * sigma) - nn * (2.0 * d1.dot(d2));
    let change = kappa * (1.0 / (sigma.det_powi(5)));
    if ![t, nn, change].into_iter().all(Vec3::is_finite) {
        return Err(KernelError::Failed("match: the seam's shape is not finite".into()));
    }
    Ok((t, nn * (1.0 / (sigma * sigma)), change))
}

/// How far the rebuilt surface strays from the original one: the root mean square of the
/// distances from a grid of its samples to the original surface.
fn deviation(made: &Patch, original: &Patch) -> Result<f64> {
    let ranges = made.ranges;
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for i in 0..GRID {
        for j in 0..GRID {
            let u = ranges[0].0 + (ranges[0].1 - ranges[0].0) * i as f64 / (GRID - 1) as f64;
            let v = ranges[1].0 + (ranges[1].1 - ranges[1].0) * j as f64 / (GRID - 1) as f64;
            let Some(q) = made.surface.point([u, v]) else { continue };
            let Some((_, d)) = original.normal_near(q) else { continue };
            if d.is_finite() {
                sum += d * d;
                n += 1;
            }
        }
    }
    if n == 0 {
        return Err(KernelError::Failed("match: the original surface cannot be sampled".into()));
    }
    Ok((sum / n as f64).sqrt())
}

#[cfg(test)]
#[path = "matchsurf_tests.rs"]
mod tests;
