//! Trim: a surface body cut where a tool meets it (a plane, another body's face or complete
//! bounded sheet, or sketch curves swept onto it or dropped square onto it), keeping the side
//! of a point or the regions points pick; and Mutual Trim: two surfaces cut by each other, each
//! keeping its picked side, extended to meet first when one stops short of the other.

use cad_geom::plane_geom::{DirectedWall, WallFace, WallPlanes};
use solidcore_ops::beside::points_beside;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::{Plane, Seg2, Vec3};
use solidcraft_geom::prelude::*;
use std::cell::Cell;

use crate::body::Body;
use crate::splitface::{SplitTool, ToolSide};
use crate::surface_extend::{ExtendLimit, ExtendMode, ExtendOptions};
use crate::{FurtherSide, KernelError, OtherThere, Result, ShortSides};

/// Most points one trim picks with.
const MAX_PICKS: usize = 10_000;

pub use solidcraft_kernel_api::TrimKeep;

/// `keep` picks something, with finite points, and not too many.
fn check_keep(keep: &TrimKeep<'_>) -> Result<()> {
    let at = keep.points();
    if at.is_empty() {
        return Err(KernelError::Invalid("pick what to keep".into()));
    }
    if at.len() > MAX_PICKS {
        return Err(KernelError::Invalid("too many points to keep".into()));
    }
    if at.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("a point to keep is not finite".into()));
    }
    if let TrimKeep::CutOff { off, .. } = keep
        && off.iter().any(|p| !p.is_finite())
    {
        return Err(KernelError::Invalid("a corner to cut off is not finite".into()));
    }
    Ok(())
}

/// A surface body trimmed by a tool: its faces are cut where the tool meets them and the
/// pieces on the side of `keep` are kept. The result's history is over `[body]`.
pub fn trim(body: &Body, tool: &SplitTool, keep: Vec3) -> Result<Body> {
    trim_keep(body, tool, TrimKeep::Side(keep))
}

/// Trim by the complete bounded cutting sheet, keeping the connected regions picked by
/// `keep`. A multi-face sheet has no single global side: `Side` picks its connected region,
/// as it does for a tool of several sketch curves. The result's history is over `[body]`.
///
/// The tool may be a solid (#34048): the surface is cut where the solid's boundary meets it, its
/// faces as they are, and `Side` keeps every region on the side of the solid its point is on,
/// inside the material or outside it, while `Regions` picks regions as for a sheet. `body` holds no
/// material either way: a surface that closes on itself comes emptied ([`crate::as_surface`]).
pub fn trim_sheet_keep(body: &Body, sheet: &Body, keep: TrimKeep) -> Result<Body> {
    sheet_trim(body, sheet, keep)?.ok_or_else(|| does_not_part(sheet))
}

/// The refusal of a whole-body trim whose tool separates no region.
fn does_not_part(sheet: &Body) -> KernelError {
    KernelError::Invalid(if sheet.is_surface() {
        "the cutting surface does not part this surface: it misses it, only touches it, or ends inside it".into()
    } else {
        "the cutting solid does not part this surface: the surface lies wholly inside or outside it, or only touches it".into()
    })
}

/// The operations [`trim_sheet_keep_with`] is made of: the router's, so that the kernel holding the
/// bodies makes each.
pub struct SheetTrimOps<'a> {
    /// A solid's boundary as a surface body ([`crate::as_surface`]).
    pub as_surface: &'a dyn Fn(&Body) -> Result<Body>,
    /// A surface body split into its regions ([`split_sheet_where_it_cuts`]).
    pub split: &'a dyn Fn(&Body, &Body) -> Result<Option<Vec<Body>>>,
    /// Regions sewn where they meet, at the kernel's working tolerance ([`crate::stitch`]).
    pub stitch: &'a dyn Fn(&[&Body]) -> Result<Body>,
}

/// [`trim_sheet_keep`] of bodies another kernel holds, made of `ops`: `body` split into its regions
/// by the sheet, or by the solid's boundary, the regions `keep` says kept, and several of them sewn
/// where the cut parted them. Picks are told apart as solidcore's trim tells them: the region
/// nearest a point, refused where two are as near within the bodies' tolerance; beside a solid, a
/// region's side at a point inside each of its faces. The result's history is over `[body]`.
pub fn trim_sheet_keep_with(body: &Body, sheet: &Body, keep: TrimKeep, ops: &SheetTrimOps<'_>) -> Result<Body> {
    body.refuse_mesh("trim")?;
    sheet.refuse_mesh("a trim tool")?;
    check_trim(body, sheet, &keep)?;
    let boundary;
    let cutter = if sheet.is_surface() {
        sheet
    } else {
        boundary = (ops.as_surface)(sheet)?;
        &boundary
    };
    let regions = (ops.split)(body, cutter)?.ok_or_else(|| does_not_part(sheet))?;
    let kept = match keep {
        TrimKeep::Side(p) if !sheet.is_surface() => regions_beside(&regions, sheet, p)?,
        _ => regions_picked(&regions, sheet, keep.points())?,
    };
    let kept: Vec<&Body> = regions.iter().zip(&kept).filter_map(|(region, kept)| kept.then_some(region)).collect();
    let mut out = match kept[..] {
        [] => return Err(KernelError::Failed("trim: no region of the surface was picked".into())),
        [one] => Body::clone(one),
        _ => {
            let counts = crate::record::counts(&[body]);
            let sewn = (ops.stitch)(&kept)?;
            let parts = kept.iter().map(|b| b.history()).collect::<Option<Vec<_>>>();
            let history = sewn.history().cloned().zip(parts).and_then(|(h, parts)| crate::boolean_record::composed(h.over(&parts)));
            let sewn = sewn.with_checked_history(history, &counts);
            // Every region of a surface that closes on itself closes again: still no material.
            if sewn.is_surface() {
                sewn
            } else {
                let emptied = (ops.as_surface)(&sewn)?;
                let history = crate::boolean_record::through(&emptied, 0, sewn.history());
                emptied.with_checked_history(history, &counts)
            }
        }
    };
    out.regularization_protected = true;
    Ok(out)
}

/// For each of `regions`, whether a point of `at` picks it: the region nearest the point, refused
/// where the next is as near within the bodies' tolerance (the point is on the cut), or a distance
/// isn't a finite number.
fn regions_picked(regions: &[Body], sheet: &Body, at: &[Vec3]) -> Result<Vec<bool>> {
    let tolerance = regions.iter().map(Body::tolerance).fold(sheet.tolerance(), f64::max);
    let mut kept = vec![false; regions.len()];
    for p in at {
        let mut nearest: Option<(f64, &mut bool)> = None;
        let mut next = f64::INFINITY;
        for (region, kept) in regions.iter().zip(&mut kept) {
            let measured = region.nearest_face(*p).filter(|(distance, _)| distance.is_finite());
            // (a stop looks like any other failure here: another kernel can't say which it was)
            let (distance, _) = measured.ok_or_else(|| {
                if crate::blend::cancelled() {
                    KernelError::Stopped("trim: cancelled while a keep point was measured".into())
                } else {
                    KernelError::Failed("trim: the kernel can't measure the distance from a keep point to the surface's faces".into())
                }
            })?;
            match &nearest {
                Some((least, _)) if *least <= distance => next = next.min(distance),
                _ => {
                    if let Some((least, _)) = nearest.replace((distance, kept)) {
                        next = next.min(least);
                    }
                }
            }
        }
        let Some((least, kept)) = nearest else { continue };
        if next - least <= tolerance {
            return Err(pick_on_the_cut());
        }
        *kept = true;
    }
    Ok(kept)
}

/// For each of `regions`, whether it lies on the side of `solid` that `side` is on, told by a point
/// inside each of its faces; a face on the solid's boundary tells nothing. Refused where that leaves
/// a region's side open or its faces disagree, and where every region is on one side.
fn regions_beside(regions: &[Body], solid: &Body, side: Vec3) -> Result<Vec<bool>> {
    use solidcore_ops::trim::{REGION_ON_BOTH_SIDES, SHEET_ON_THE_SOLID_BOUNDARY, SOLID_PICK_ON_THE_BOUNDARY};
    let within = |p: Vec3| {
        solid.classify_point(p).map(|class| match class {
            crate::PointClass::Inside => Some(true),
            crate::PointClass::Outside => Some(false),
            crate::PointClass::OnBoundary => None,
        })
    };
    let want = within(side)?.ok_or_else(|| solid_words(SOLID_PICK_ON_THE_BOUNDARY))?;
    let mut kept = Vec::with_capacity(regions.len());
    for region in regions {
        let mut told = None;
        for face in 0..region.face_count() {
            let Some(inside) = within(region.point_inside_face(face)?)? else { continue };
            if told.is_some_and(|was| was != inside) {
                return Err(solid_words(REGION_ON_BOTH_SIDES));
            }
            told = Some(inside);
        }
        kept.push(told.ok_or_else(|| solid_words(SHEET_ON_THE_SOLID_BOUNDARY))? == want);
    }
    if kept.iter().all(|k| *k) || !kept.contains(&true) {
        return Err(does_not_part(solid));
    }
    Ok(kept)
}

/// [`trim_sheet_keep`]'s trim, `None` where the sheet separates no region of `body` (it misses
/// it, only touches it, or ends inside a face), as [`split_sheet_where_it_cuts`] tells it. A
/// point to keep on the cut is refused as invalid input, in words that say what to do. A tool
/// that is no surface is a solid, whose boundary cuts ([`solidcraft_smlib::Brep::trim_sheet_by_solid`]):
/// `None` too where keeping a side would keep every region.
fn sheet_trim(body: &Body, sheet: &Body, keep: TrimKeep) -> Result<Option<Body>> {
    body.require_brep("trim")?;
    sheet.require_brep("a trim tool")?;
    check_trim(body, sheet, &keep)?;
    let by_solid = !sheet.is_surface();
    crate::guard("trim sheet", || {
        let (target, order) = crate::splitface::tagged("trim sheet", body)?;
        let tool = crate::native::smlib_body(sheet)?;
        let points: Vec<[f64; 3]> = keep.points().iter().map(|p| [p.x, p.y, p.z]).collect();
        let made = if by_solid {
            let side = match keep {
                TrimKeep::Side(p) => Some([p.x, p.y, p.z]),
                TrimKeep::Regions(_) | TrimKeep::CutOff { .. } => None,
            };
            target.trim_sheet_by_solid(&tool, side, &points)
        } else {
            target.trim_sheet(&tool, &points)
        };
        let result = match made {
            Ok(result) => result,
            Err(solidcraft_smlib::Error::Refused(solidcore_ops::Error::CurveDoesNotCut)) => return Ok(None),
            Err(solidcraft_smlib::Error::Refused(solidcore_ops::Error::Unsupported(why))) if why == solidcore_ops::trim::SHEET_PICK_ON_A_CUT => {
                return Err(pick_on_the_cut());
            }
            Err(e) if by_solid => return Err(solid_refusal(e)),
            Err(e) => return Err(crate::smlib_error("trim sheet", e)),
        };
        let (mut out, history) = crate::splitface::brought_back("trim sheet", body, &order, &result)?;
        out.regularization_protected = true;
        Ok(Some(out.with_checked_history(Some(history), &crate::record::counts(&[body]))))
    })
}

/// What a whole-body trim takes: something to keep, two bodies, and a surface body to trim.
fn check_trim(body: &Body, sheet: &Body, keep: &TrimKeep<'_>) -> Result<()> {
    check_keep(keep)?;
    if std::ptr::eq(body, sheet) {
        return Err(KernelError::Invalid("a surface cannot trim itself".into()));
    }
    if !body.is_surface() {
        return Err(KernelError::Invalid("a trim by a whole body takes a surface body to trim".into()));
    }
    Ok(())
}

/// The error `e` of [`solidcore_ops::trim::trim_sheet_by_solid`], its own refusals in words that
/// say what to do and any other as the kernel's.
fn solid_refusal(e: solidcraft_smlib::Error) -> KernelError {
    use solidcore_ops::trim::{REGION_ON_BOTH_SIDES, SHEET_ON_THE_SOLID_BOUNDARY, SOLID_PICK_ON_THE_BOUNDARY};
    match &e {
        solidcraft_smlib::Error::Refused(solidcore_ops::Error::Unsupported(why))
            if [REGION_ON_BOTH_SIDES, SHEET_ON_THE_SOLID_BOUNDARY, SOLID_PICK_ON_THE_BOUNDARY].contains(why) =>
        {
            solid_words(why)
        }
        _ => crate::smlib_error("trim by a solid", e),
    }
}

/// The refusal `why` of a trim by a solid, in words that say what to do.
fn solid_words(why: &'static str) -> KernelError {
    use solidcore_ops::trim::{SHEET_ON_THE_SOLID_BOUNDARY, SOLID_PICK_ON_THE_BOUNDARY};
    KernelError::Invalid(match why {
        SOLID_PICK_ON_THE_BOUNDARY => {
            format!("{why}: pick a point inside the solid to keep the surface inside it, or outside it to keep the rest")
        }
        SHEET_ON_THE_SOLID_BOUNDARY => {
            format!("{why}, so its side can't be told: pick the parts to keep with a list of points instead")
        }
        // One uncut piece: a list of points could only keep or drop it whole.
        _ => format!("{why}: the solid did not cut it where it crosses the solid's boundary"),
    })
}

/// A surface body split by the complete bounded surface body `sheet` into its connected regions,
/// each region its own body: the faces are cut where the sheet's faces meet them, as they are
/// and never extended, as [`trim_sheet_keep`] cuts them. Every region is kept, so together the
/// parts are the whole of `body`. `None` when the sheet separates no region of `body` (it
/// misses it, only touches it, or ends inside a face): one of several tools may cross only some
/// of the pieces the others leave. Each part's history is over `[body]`, each face the face of
/// `body` it is a piece of. `body` may be closed: a closed sheet (a full turn of a surface, which
/// [`Body::is_surface`] cannot tell from a solid) splits into open regions the same way, so the
/// caller decides that `body` is a surface.
pub fn split_sheet_where_it_cuts(body: &Body, sheet: &Body) -> Result<Option<Vec<Body>>> {
    let _span = solidcraft_profile::span("kernel", "split_sheet_where_it_cuts");
    body.require_brep("split")?;
    sheet.require_brep("a split tool")?;
    if std::ptr::eq(body, sheet) {
        return Err(KernelError::Invalid("a surface cannot split itself".into()));
    }
    if !sheet.is_surface() {
        return Err(KernelError::Invalid("a surface body splits only along other surface bodies".into()));
    }
    crate::guard("split sheet", || {
        let (target, order) = crate::splitface::tagged("split sheet", body)?;
        let tool = crate::native::smlib_body(sheet)?;
        let parts = match target.split_sheet(&tool) {
            Ok(parts) => parts,
            Err(solidcraft_smlib::Error::Refused(solidcore_ops::Error::CurveDoesNotCut)) => return Ok(None),
            Err(e) => return Err(crate::smlib_error("split sheet", e)),
        };
        let counts = crate::record::counts(&[body]);
        parts
            .iter()
            .map(|part| {
                let (mut out, history) = crate::splitface::brought_back("split sheet", body, &order, part)?;
                out.regularization_protected = true;
                Ok(out.with_checked_history(Some(history), &counts))
            })
            .collect::<Result<Vec<_>>>()
            .map(Some)
    })
}

/// A surface body trimmed by a tool, keeping what `keep` says. Each kept face is the face it is
/// a piece of (its history is over `[body]`).
///
/// The body is split where the tool meets it ([`crate::splitface::split_if_crossed`]), each piece's side
/// read at a point inside it ([`face_sides`]), and the pieces not kept are taken away ([`crate::surfaces::faces_taken_away`]); both carry their history, so the kept
/// faces are the body's own, cut.
pub fn trim_keep(body: &Body, tool: &SplitTool, keep: TrimKeep) -> Result<Body> {
    trim_keep_if_crossed(body, tool, keep)?.ok_or_else(crate::splitface::misses_the_faces)
}

/// [`trim_keep`], `None` where the tool misses the whole body instead of that refusal (#32938: a
/// caller that goes on with the body as it is reads the miss here, not in the refusal's words);
/// a tool that stops inside the body, and every other failure, is still an error.
pub(crate) fn trim_keep_if_crossed(body: &Body, tool: &SplitTool, keep: TrimKeep) -> Result<Option<Body>> {
    let apart = match keep {
        TrimKeep::CutOff { at, off } => Some(crate::splitface::far_points(at, off)),
        _ => None,
    };
    trim_keep_apart_if_crossed(body, tool, keep, apart.as_ref())
}

/// [`trim_keep_if_crossed`] by a face tool that has to part `apart`, if anything
/// ([`crate::splitface::split_apart_if_crossed`]).
pub(crate) fn trim_keep_apart_if_crossed(
    body: &Body,
    tool: &SplitTool,
    keep: TrimKeep,
    apart: Option<&crate::splitface::FarPoints>,
) -> Result<Option<Body>> {
    body.require_brep("trim")?;
    check_keep(&keep)?;
    let all: Vec<usize> = (0..body.face_count()).collect();
    let split = match apart {
        Some(apart) => crate::splitface::split_apart_if_crossed(body, &all, tool, apart)?.map(|(split, _, _)| split),
        None => crate::splitface::split_if_crossed(body, &all, tool)?.map(|(split, _)| split),
    };
    let Some(split) = split else { return Ok(None) };
    keep_pieces(body, &split, tool, keep, nearest_faces).map(Some)
}

/// Which face of a body each point picks, given the region of each face: [`nearest_faces`] or
/// [`closest_faces`].
type Picker = fn(&Body, &[Vec3], &[usize]) -> Result<Vec<usize>>;

/// What `keep` says of `split`, `body` split where `tool` meets it ([`trim_keep`]): the side of
/// one point, or the regions of the faces `pick` says the points are on.
fn keep_pieces(body: &Body, split: &Body, tool: &SplitTool, keep: TrimKeep, pick: Picker) -> Result<Body> {
    let kept: Vec<bool> = match keep {
        TrimKeep::Side(p) if crate::splitface::field_count(tool)? == 1 => side_kept(body, split, tool, p)?,
        _ => {
            let (region, count) = crate::splitface::regions(split, tool)?;
            let picked = pick(split, keep.points(), &region)?;
            regions_kept(&region, count, &picked)
        }
    };
    let dropped = dropped_of(&kept)?;
    // The split's lines are the trim's cut, which the pieces kept do not keep.
    let trimmed = if dropped.is_empty() { split.clone() } else { crate::surfaces::faces_taken_away(split, &dropped)? };
    // The kept pieces are the split's own; its history carries them back to `body`.
    Ok(crate::record::after(trimmed, split, &crate::record::counts(&[body])))
}

/// For each face of `split` (`body` cut by `tool`, a tool of one field), whether it lies on the
/// side of the tool `p` is on.
fn side_kept(body: &Body, split: &Body, tool: &SplitTool, p: Vec3) -> Result<Vec<bool>> {
    let side = ToolSide::of(tool, body)?;
    let want = side.at(p);
    if !want.is_finite() {
        return Err(KernelError::Invalid("the side of the tool the point is on can't be told".into()));
    }
    // A bounded tool can cut one part of a sheet and end there: the rest then lies on both sides
    // of its surface, and a point on a piece means that piece (#42620).
    if matches!(tool, SplitTool::Face { .. })
        && let Some(kept) = piece_kept(split, tool, &side, p)?
    {
        return Ok(kept);
    }
    Ok(face_sides(split, &side)?.into_iter().map(|x| (x >= 0.0) == (want >= 0.0)).collect())
}

/// For `p` on a piece of `split`, whether each face lies in a region on the same side of the cut
/// as that piece's, each region's side read on its faces beside the cut's edges. `None` for a
/// point off the sheet, or where a region's side can't be told: the side of the point says then.
fn piece_kept(split: &Body, tool: &SplitTool, side: &ToolSide, p: Vec3) -> Result<Option<Vec<bool>>> {
    let (region, count) = crate::splitface::regions(split, tool)?;
    if count < 2 {
        return Ok(None);
    }
    let on = touch_of(split);
    let Some(at) = exact_nearest_faces(split, &[p])?.first().copied().flatten() else { return Ok(None) };
    if !split.face_distances_near(p, on)?.iter().any(|(_, d)| *d <= on) {
        return Ok(None);
    }
    // A step off a cut's edge, and how near its face a point there must be to be on it.
    let step = split.size() * 1e-3;
    let near = step * 0.1;
    let record = split.record();
    let mut vote = vec![0_i32; count];
    for e in &record.edges {
        let faces: Vec<usize> = e.uses.iter().map(|u| u.face as usize).collect();
        let Some(first) = faces.first().and_then(|f| region.get(*f)) else { continue };
        // The cut runs along the edges between faces of different regions.
        if faces.iter().all(|f| region.get(*f) == Some(first)) {
            continue;
        }
        let curve = ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("trim: an edge's curve: {err}")))?;
        let [t0, t1] = e.interval;
        for f in faces {
            let Some(face) = record.faces.get(f) else { continue };
            let surface = ExactSurface::new(face.parameters()).map_err(|err| KernelError::Failed(format!("trim: face {f}'s surface: {err}")))?;
            let Some(beside) = points_beside(&surface, &curve, t0 + (t1 - t0) * 0.5, step) else { continue };
            for q in beside {
                if !split.face_distances_near(q, near)?.iter().any(|(g, d)| *g == f && *d <= near) {
                    continue;
                }
                let x = side.at(q);
                if let Some(v) = region.get(f).and_then(|r| vote.get_mut(*r))
                    && x.is_finite()
                    && x != 0.0
                {
                    *v += if x > 0.0 { 1 } else { -1 };
                }
            }
        }
    }
    let Some(want) = region.get(at).and_then(|r| vote.get(*r)).copied() else { return Ok(None) };
    if vote.contains(&0) {
        return Ok(None);
    }
    Ok(Some(region.iter().map(|r| vote.get(*r).is_some_and(|v| (*v > 0) == (want > 0))).collect()))
}

/// For each face, whether its region (`region`, each face's, of `count`) holds a face of
/// `picked`.
fn regions_kept(region: &[usize], count: usize, picked: &[usize]) -> Vec<bool> {
    let mut wanted = vec![false; count];
    for f in picked {
        if let Some(w) = region.get(*f).and_then(|r| wanted.get_mut(*r)) {
            *w = true;
        }
    }
    region.iter().map(|r| wanted.get(*r).copied().unwrap_or(false)).collect()
}

/// The faces not `kept`, refused where nothing is kept.
fn dropped_of(kept: &[bool]) -> Result<Vec<usize>> {
    if !kept.iter().any(|k| *k) {
        return Err(KernelError::Invalid("nothing is left on that side of the tool".into()));
    }
    Ok(kept.iter().enumerate().filter(|(_, k)| !**k).map(|(i, _)| i).collect())
}

/// What `keep` says of `split`, `x` cut by `tool` (the surface of a face, extended) where either
/// surface of a mutual trim has several faces ([`meet`]): the side of one point, or the regions
/// of the faces the points are on by each face's exact closest point ([`closest_faces`]). A
/// region is parted only where `x` is cut ([`cut_regions`]). Each kept face is the face of `x` it
/// is a piece of: the history is over `[x]`, `split`'s own where every piece is kept.
fn keep_cut(x: &Body, split: &Body, tool: &SplitTool, keep: TrimKeep) -> Result<Body> {
    let kept = match keep {
        TrimKeep::Side(p) => side_kept(x, split, tool, p)?,
        TrimKeep::Regions(at) | TrimKeep::CutOff { at, .. } => {
            let (region, count) = cut_regions(x, split, tool)?;
            regions_kept(&region, count, &closest_faces(split, at, &region)?)
        }
    };
    let dropped = dropped_of(&kept)?;
    if dropped.is_empty() {
        return Ok(split.clone());
    }
    Ok(crate::record::after(crate::surfaces::faces_taken_away(split, &dropped)?, split, &crate::record::counts(&[x])))
}

/// The regions of `split`, `x` cut by `tool` (the surface of a face, extended), as
/// [`crate::splitface::regions`] gives them, but parted only at the cut: an edge the cut made
/// (one no edge of `x` was before, by `split`'s history), or a join of the faces of `x` that lies
/// on the tool (its quarter, middle and three-quarter points within [`touch_of`]: the cut runs
/// along it). A join of `x` beside the cut, however near it, joins its faces.
fn cut_regions(x: &Body, split: &Body, tool: &SplitTool) -> Result<(Vec<usize>, usize)> {
    let on_cut = on_the_cut(x, split, tool)?;
    crate::splitface::regions_where(split, |k, _| Ok(on_cut.get(k) == Some(&true)))
}

/// For each edge of `split`, `x` cut by `tool`, whether the cut runs along it ([`cut_regions`]).
fn on_the_cut(x: &Body, split: &Body, tool: &SplitTool) -> Result<Vec<bool>> {
    let history = split.history().ok_or_else(|| KernelError::Failed("mutual trim: the cut surface has no history".into()))?;
    let side = ToolSide::of(tool, x)?;
    let touch = touch_of(x);
    let along = |(k, e): (usize, &solidcore_record::brep::Edge)| -> Result<bool> {
        let made = history.edges.get(k).is_none_or(|p| !p.origins.iter().any(|o| matches!(o, crate::history::EdgeOrigin::Edge { .. })));
        if made {
            return Ok(true);
        }
        let curve = ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("trim: an edge's curve: {err}")))?;
        let [t0, t1] = e.interval;
        let at: Vec<Vec3> = [0.25, 0.5, 0.75].iter().filter_map(|s| curve.point(t0 + (t1 - t0) * s)).collect();
        Ok(at.len() == 3 && at.iter().all(|p| side.at(*p).abs() <= touch))
    };
    split.record().edges.iter().enumerate().map(along).collect()
}

/// The walls of a surface extrude (`walls`, swept along `along`) cut where they first run into
/// `bodies`, as solidcore-ops does it ([`solidcore_ops::stop::stop_at_bodies`]): each body's
/// faces exactly as they are, bounded where they end and never extended, imprinted on the walls
/// in turn. The pieces kept are those joined to the walls' start, without crossing an edge a
/// body cut: `starts` are corners of the walls at their start, one on each chain. Mesh bodies
/// and bodies apart from the walls cut nothing.
///
/// Each kept piece must lie on the start side of every cut edge that bounds it, so it stops
/// where it first meets a body all along. A piece that runs on past a body beside it (a body
/// covering only part of a wall, the wall running past its side) is refused: keeping it would
/// keep wall above that body.
///
/// The second value is whether any body cut the walls; where none did they come back whole.
/// Each kept face is the face of `walls` it is a piece of: the history is over `[walls]`, as
/// [`trim_keep`]'s.
pub fn stop_at_bodies(walls: &Body, bodies: &[&Body], starts: &[Vec3], along: Vec3) -> Result<(Body, bool)> {
    const NAME: &str = "the imprint of the bodies in the walls' way";
    let _span = solidcraft_profile::span("kernel", "stop_at_bodies");
    walls.require_brep("trim")?;
    check_keep(&TrimKeep::Regions(starts))?;
    let no_form = || KernelError::Failed(format!("{NAME}: a body has no solidcore form"));
    let form = walls.ops_body().ok_or_else(no_form)?;
    let (ops, order) = (&form.0, &form.1);
    let mut forms = Vec::new();
    for b in bodies {
        if b.is_mesh() || crate::apart(walls, b)? {
            continue;
        }
        forms.push(b.ops_body().ok_or_else(no_form)?);
    }
    let tools: Vec<&solidcore_ops::Body> = forms.iter().map(|f| &f.0).collect();
    if tools.is_empty() {
        return Ok((walls.clone(), false));
    }
    let starts: Vec<[f64; 3]> = starts.iter().map(|s| [s.x, s.y, s.z]).collect();
    let stopped = stopped(NAME, || solidcore_ops::stop::stop_at_bodies(ops, order, &tools, &starts, [along.x, along.y, along.z]))?;
    match stopped {
        Some(stopped) => Ok((pieces(stopped, walls)?, true)),
        None => Ok((walls.clone(), false)),
    }
}

/// `long`, the surface body `original` extended past some of its edges, cut where it first runs
/// into `target`, as solidcore-ops does it ([`solidcore_ops::stop::stop_extension`]): the target's
/// faces exactly as they are, never extended. The pieces kept are those joined to `inside`, points
/// inside the original's faces, and `moved` the edges of `long` known to be edges of the original
/// moved out, far wherever they lie. An extension part of which never meets the target, or that runs on
/// past a side of it, is refused. The history is over `[long]`, as [`stop_at_bodies`]'s.
pub(crate) fn stop_extension(
    long: &Body,
    moved: &std::collections::BTreeSet<usize>,
    original: &Body,
    inside: &[Vec3],
    target: &Body,
) -> Result<Body> {
    const NAME: &str = "the imprint of the body the surface extends up to";
    let _span = solidcraft_profile::span("kernel", "stop_extension");
    if target.is_mesh() {
        return Err(KernelError::Invalid("not supported yet: extending a surface up to a mesh body (pick a solid or surface body)".into()));
    }
    let missed = || KernelError::Invalid("part of the extension never meets the body it would extend up to".into());
    if crate::apart(long, target)? {
        return Err(missed());
    }
    let no_form = || KernelError::Failed(format!("{NAME}: a body has no solidcore form"));
    let (form, before, tool) =
        (long.ops_body().ok_or_else(no_form)?, original.ops_body().ok_or_else(no_form)?, target.ops_body().ok_or_else(no_form)?);
    let inside: Vec<[f64; 3]> = inside.iter().map(|p| [p.x, p.y, p.z]).collect();
    let stopped = stopped(NAME, || solidcore_ops::stop::stop_extension(&form.0, &form.1, moved, &before.0, &inside, &tool.0))?;
    pieces(stopped.ok_or_else(missed)?, long)
}

/// The faces of `target` (in its face order, least first) that `long`, the surface body
/// `original` extended past some of its edges, first meets, each with points along the edges
/// where it does ([`solidcore_ops::stop::faces_met_first`]): those the kept extension lies
/// before, not a side it runs along or a far side it runs on past; a sheet that ends inside the
/// extension too. `inside` are points inside the original's faces. None where the target is a
/// mesh body, lies apart from the extension, or is met from in front nowhere.
pub(crate) fn faces_met_first(long: &Body, original: &Body, inside: &[Vec3], target: &Body) -> Result<Vec<(usize, Vec<Vec3>)>> {
    const NAME: &str = "the faces of the body the extension first meets";
    let _span = solidcraft_profile::span("kernel", "faces_met_first");
    if target.is_mesh() || crate::apart(long, target)? {
        return Ok(Vec::new());
    }
    let no_form = || KernelError::Failed(format!("{NAME}: a body has no solidcore form"));
    let (form, before, tool) =
        (long.ops_body().ok_or_else(no_form)?, original.ops_body().ok_or_else(no_form)?, target.ops_body().ok_or_else(no_form)?);
    let inside: Vec<[f64; 3]> = inside.iter().map(|p| [p.x, p.y, p.z]).collect();
    let met = stopped(NAME, || solidcore_ops::stop::faces_met_first(&form.0, &form.1, &before.0, &inside, &tool.0, &tool.1))?;
    Ok(met.into_iter().map(|m| (m.face, m.points.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect())).collect())
}

/// Whether `target` cuts strictly into the interior of a face of `surface`
/// ([`solidcore_ops::stop::crosses_body_interior`]): `false` when `target` is a mesh, lies apart
/// from `surface`, or only touches `surface` along its existing edges.
pub(crate) fn crosses_body_interior(surface: &Body, target: &Body) -> Result<bool> {
    const NAME: &str = "checking whether the extension runs through the body";
    let _span = solidcraft_profile::span("kernel", "crosses_body_interior");
    if target.is_mesh() || crate::apart(surface, target)? {
        return Ok(false);
    }
    let no_form = || KernelError::Failed(format!("{NAME}: a body has no solidcore form"));
    let (form, tool) = (surface.ops_body().ok_or_else(no_form)?, target.ops_body().ok_or_else(no_form)?);
    stopped(NAME, || solidcore_ops::stop::crosses_body_interior(&form.0, &form.1, &tool.0))
}

/// What an extrude To Next found ([`extrude_to_next`]), over solidcore's body: kernel-api's value.
pub type ToNextEnd = solidcraft_kernel_api::op_values::ToNextEnd<Body>;

/// A solid extrude To Next, as solidcore-ops does it ([`solidcore_ops::stop::extrude_to_next`]):
/// the straight prism `prism`, run along `along` from its start cap past every body, cut where
/// each part of it first meets the material of `bodies`, or, where it starts inside it, where it
/// leaves it. Mesh bodies and bodies apart from the prism stop nothing. The kept solid's faces
/// are each the prism's face or the body's face it is a piece of: its history is over
/// `[prism, bodies…]`.
pub fn extrude_to_next(prism: &Body, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    let _span = solidcraft_profile::span("kernel", "extrude_to_next");
    prism.require_brep("extrude To Next")?;
    to_next("the extrude To Next", prism, bodies, |(prism, order), bodies| {
        solidcore_ops::stop::extrude_to_next(prism, order, bodies, [along.x, along.y, along.z])
    })
}

/// [`extrude_to_next`] for the tool of a cut ([`solidcore_ops::stop::cut_to_next`]): of a
/// profile partly inside `bodies` and partly outside, the part inside is kept.
pub fn cut_to_next(prism: &Body, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    let _span = solidcraft_profile::span("kernel", "extrude_to_next");
    prism.require_brep("extrude To Next")?;
    to_next("the extrude To Next", prism, bodies, |(prism, order), bodies| {
        solidcore_ops::stop::cut_to_next(prism, order, bodies, [along.x, along.y, along.z])
    })
}

/// A straight wall ([`straight_wall`]): the solid, what each of its faces is, and where it starts and
/// ends, by its record's faces and edges.
pub(crate) struct StraightWall {
    /// The wall.
    pub body: Body,
    /// What each of its faces is, in face order.
    pub faces: Vec<WallFace>,
    /// Where it starts and ends.
    pub ends: solidcore_ops::stop::PrismEnds,
}

/// The solid `wall` describes, run on by `travel` and `thickness` across. With `draft`, a pull and an
/// angle, its two long sides lean about the plane square to the pull through the middle of the wall's
/// line, or through the point it has its thickness at ([`DirectedWall::draft_plane`]), as
/// [`crate::draft_faces`] leans them; sides that meet before the travel ends close the wall in an
/// edge there.
///
/// # Errors
/// A pull without a direction, a draft the kernel cannot lean the sides by, or one that closes the
/// wall on the segment it starts from.
pub(crate) fn straight_wall(wall: &DirectedWall, travel: f64, thickness: f64, draft: Option<(Vec3, f64)>) -> Result<StraightWall> {
    let neutral = |(pull, angle): (Vec3, f64)| {
        let (neutral, pull) = wall.draft_plane(pull).ok_or_else(|| KernelError::Invalid("the draft needs a pull direction".into()))?;
        Ok::<_, KernelError>((neutral, pull, angle))
    };
    let draft = draft.map(neutral).transpose()?;
    wall_between(&wall.planes(travel, thickness), draft.as_ref().map(|(neutral, pull, angle)| (neutral, *pull, *angle)))
}

/// [`straight_wall`] between its planes, `draft` a neutral plane, a pull and an angle.
fn wall_between(wall: &WallPlanes, draft: Option<(&Plane, Vec3, f64)>) -> Result<StraightWall> {
    let [(_, [origin, _]), ..] = wall.planes;
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let sides = wall.planes.iter().map(|&(face, plane)| {
        let [at, out] = match (face, draft) {
            (WallFace::Below | WallFace::Above, Some((neutral, pull, angle))) => {
                let neutral = [neutral.origin, neutral.normal()].map(arr);
                stopped(WALL, || solidcore_ops::offset::drafted_plane(plane.map(arr), neutral, arr(pull), angle))?
            }
            _ => plane.map(arr),
        };
        Ok(crate::HalfSpace { n: Vec3::from(out), d: cad_geom::vector::distance_along(at, arr(origin), out) })
    });
    let sides = sides.collect::<Result<Vec<_>>>()?;
    let (prism, on) = crate::polyhedron::convex_polyhedron_sides_about(origin, &sides)?;
    let faces = on
        .iter()
        .map(|&side| wall.planes.get(side).map(|(face, _)| *face))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| KernelError::Internal(format!("{WALL}: a face on none of its planes")))?;
    let all = |of: WallFace| faces.iter().enumerate().filter(|(_, f)| **f == of).map(|(i, _)| i).collect::<Vec<_>>();
    // What each edge lies between.
    let between: Vec<Vec<WallFace>> =
        prism.record().edges.iter().map(|e| e.uses.iter().filter_map(|u| faces.get(u.face as usize).copied()).collect()).collect();
    // The start is a strip between both sides and both ends, unless the sides meet on it.
    if between.iter().filter(|of| of.contains(&WallFace::Start)).count() != 4 {
        return Err(KernelError::Invalid("the draft closes the wall on the line it starts from".into()));
    }
    let tip = |of: &Vec<WallFace>| of.contains(&WallFace::Below) && of.contains(&WallFace::Above);
    let ends = solidcore_ops::stop::PrismEnds {
        start: all(WallFace::Start),
        far: all(WallFace::Far),
        tip: between.iter().enumerate().filter(|(_, of)| tip(of)).map(|(i, _)| i).collect(),
    };
    Ok(StraightWall { body: prism, faces, ends })
}

/// What a refusal of a straight wall To Next names it as.
const WALL: &str = "the wall To Next";

/// A straight wall run To Next: the wall ([`straight_wall`]), cut where each part of it first meets
/// the material of `bodies` ([`extrude_to_next`]).
///
/// Where the wall starts and ends is handed on as its planes say, never told by an angle: its start
/// may be oblique to the travel, and a drafted side is no end ([`solidcore_ops::stop::prism_to_next`]).
///
/// Returns the wall before it is cut, what each of its faces is, and what it found.
///
/// # Errors
/// Those of [`straight_wall`] and [`extrude_to_next`].
pub fn wall_to_next(
    wall: &DirectedWall,
    travel: f64,
    thickness: f64,
    draft: Option<(Vec3, f64)>,
    bodies: &[&Body],
) -> Result<(Body, Vec<WallFace>, ToNextEnd)> {
    let _span = solidcraft_profile::span("kernel", "wall_to_next");
    let made = straight_wall(wall, travel, thickness, draft)?;
    let end = with_ends(&made.body, &made.ends, bodies, wall.along())?;
    Ok((made.body, made.faces, end))
}

/// [`extrude_to_next`] of a prism whose ends are given.
fn with_ends(prism: &Body, ends: &solidcore_ops::stop::PrismEnds, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    let along = [along.x, along.y, along.z];
    to_next(WALL, prism, bodies, |(prism, order), bodies| solidcore_ops::stop::prism_to_next(prism, order, ends, bodies, along))
}

/// [`extrude_to_next`], [`cut_to_next`] (`keep_inside`) or a prism whose ends are given (`ends`), as
/// [`solidcraft_kernel_api::HeldKernel::prism_to_next`] asks for them.
///
/// # Errors
/// Those of [`extrude_to_next`]; given ends together with `keep_inside`, which no operation asks for.
#[cfg(feature = "backend-loopback")]
pub(crate) fn prism_to_next(
    prism: &Body,
    ends: Option<&solidcore_ops::stop::PrismEnds>,
    bodies: &[&Body],
    along: Vec3,
    keep_inside: bool,
) -> Result<ToNextEnd> {
    match (ends, keep_inside) {
        (None, false) => extrude_to_next(prism, bodies, along),
        (None, true) => cut_to_next(prism, bodies, along),
        (Some(ends), false) => with_ends(prism, ends, bodies, along),
        (Some(_), true) => Err(KernelError::Invalid("a cut To Next takes a straight prism, without given ends".into())),
    }
}

/// A solidcore form of a body: the body and its record's order.
type Form<'a> = (&'a solidcore_ops::Body, &'a solidcore_ops::Order);

/// What `run` finds for the solid `prism` among those of `bodies` in its way ([`extrude_to_next`]),
/// as this crate's value.
fn to_next(
    name: &str,
    prism: &Body,
    bodies: &[&Body],
    run: impl FnOnce(Form<'_>, &[Form<'_>]) -> solidcore_ops::Result<solidcore_ops::stop::ToNext>,
) -> Result<ToNextEnd> {
    use solidcore_ops::stop::{NextFace, ToNext};
    let no_form = || KernelError::Failed(format!("{name}: a body has no solidcore form"));
    let form = prism.ops_body().ok_or_else(no_form)?;
    let mut forms = Vec::new();
    let mut given = Vec::new();
    for (j, b) in bodies.iter().enumerate() {
        if b.is_mesh() || crate::apart(prism, b)? {
            continue;
        }
        forms.push(b.ops_body().ok_or_else(no_form)?);
        given.push(j);
    }
    if forms.is_empty() {
        return Ok(ToNextEnd::NoBody);
    }
    let tools: Vec<Form<'_>> = forms.iter().map(|f| (&f.0, &f.1)).collect();
    let found = stopped(name, || run((&form.0, &form.1), &tools))?;
    let body_of = |k: usize| given.get(k).copied().ok_or_else(|| KernelError::Internal(format!("{name}: no body {k}")));
    Ok(match found {
        ToNext::Stopped(next) => {
            let kept = Body::from_record(next.record)?.with_color(prism.color());
            let faces = next
                .from
                .iter()
                .map(|f| match *f {
                    NextFace::Prism(p) => Ok(crate::record::from_face(0, p, crate::history::Change::Kept)),
                    NextFace::Body { body, face } => Ok(crate::record::from_face(1 + body_of(body)?, face, crate::history::Change::Modified)),
                })
                .collect::<Result<Vec<_>>>()?;
            let operands: Vec<&Body> = std::iter::once(prism).chain(bodies.iter().copied()).collect();
            let body = crate::record::attach(kept, &crate::record::counts(&operands), Some(faces), &[]);
            let hit = next.hit.iter().map(|&k| body_of(k)).collect::<Result<Vec<_>>>()?;
            ToNextEnd::Stopped { body: Box::new(body), hit, inside: next.inside }
        }
        ToNext::Missed { near } => ToNextEnd::Missed { near: Vec3::new(near[0], near[1], near[2]) },
        ToNext::RunsOnPast { body, face } => ToNextEnd::RunsOnPast { body: body_of(body)?, face },
        ToNext::Unproved { body, face } => ToNextEnd::Unproved { body: body_of(body)?, face },
        ToNext::Mixed => ToNextEnd::Mixed,
    })
}

/// A solidcore-ops stop run under this call's cancellation, its errors as this crate's.
fn stopped<T>(name: &str, stop: impl FnOnce() -> solidcore_ops::Result<T>) -> Result<T> {
    match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, stop),
        None => stop(),
    }
    .map_err(|e| match e {
        solidcore_ops::Error::Unsupported(_) | solidcore_ops::Error::Argument => KernelError::Invalid(e.to_string()),
        // a panic the session caught stays the kernel's internal error, as SMLib's do
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("{name}: {m}")),
        e => KernelError::Failed(format!("{name}: {e}")),
    })
}

/// What a stop kept of `walls`: each face the face of `walls` it is a piece of.
fn pieces(stopped: solidcore_ops::stop::Stopped, walls: &Body) -> Result<Body> {
    let kept = Body::from_record(stopped.record)?.with_color(walls.color());
    let faces = stopped.from.iter().map(|f| crate::record::from_face(0, *f, crate::history::Change::Kept)).collect();
    Ok(crate::record::attach(kept, &crate::record::counts(&[walls]), Some(faces), &[]))
}

/// A surface body trimmed along sketch curves (chains of segments in `plane`) dropped square
/// onto it: each point of a curve goes to its foot on a face's surface (the nearest point of
/// that surface, along its normal there), wherever the sketch lies, and each chain cuts the
/// faces it bounds a region on (solidcore's `trim::trim_by_dropped_curves`); a chain that bounds
/// no region on any face is refused, never left out. Dropped
/// curves have no one side, so every point of `keep` picks the region of the face nearest it,
/// as it does for a tool of several sketch curves. Each kept face is the face it is a piece of
/// (the result's history is over `[body]`).
///
/// The curves are dropped within a millionth of the body's size of their true feet (the
/// tolerance of every curve SMLib makes on a body's faces).
pub fn trim_dropped_keep(body: &Body, plane: &Plane, curves: &[Vec<Seg2>], keep: TrimKeep) -> Result<Body> {
    const NAME: &str = "trim";
    body.require_brep(NAME)?;
    check_keep(&keep)?;
    let segments: usize = curves.iter().map(Vec::len).sum();
    if segments == 0 || curves.iter().any(Vec::is_empty) {
        return Err(KernelError::Invalid("no curves to trim with".into()));
    }
    if segments > crate::splitface::MAX_SEGMENTS {
        return Err(KernelError::Invalid("too many trim curves".into()));
    }
    let dropped: Vec<Vec<_>> =
        curves.iter().map(|chain| chain.iter().map(|s| crate::smlib_sweeps::curve(plane, s)).collect::<Result<_>>()).collect::<Result<_>>()?;
    trim_dropped_curves(NAME, body, &dropped, keep.points(), dropped_refusal)
}

/// `body` cut along `chains` of 3D curves (each a list of curves meeting end to end) dropped
/// square onto its faces, keeping the regions of the faces nearest `points` (solidcore's
/// `trim::trim_by_dropped_curves`, within [`crate::smlib_sweeps::curve_tolerance`]): the core
/// of [`trim_dropped_keep`], and how Match carries a face's holes onto the surface it rebuilds.
/// A refusal of the cut is worded by `refusal`. The cut lines are an authored boundary, which
/// later rebuilds keep. Each kept face is the face it is a piece of (history over `[body]`).
pub(crate) fn trim_dropped_curves(
    name: &str,
    body: &Body,
    chains: &[Vec<solidcraft_smlib::sweeps::Curve>],
    points: &[Vec3],
    refusal: fn(solidcraft_smlib::Error) -> KernelError,
) -> Result<Body> {
    let points: Vec<[f64; 3]> = points.iter().map(|p| [p.x, p.y, p.z]).collect();
    crate::guard(name, || {
        let (target, order) = crate::splitface::tagged(name, body)?;
        let result = target.trim_by_dropped_curves(chains, &points, crate::smlib_sweeps::curve_tolerance(body)).map_err(refusal)?;
        let (mut out, history) = crate::splitface::brought_back(name, body, &order, &result)?;
        // An authored boundary: later rebuilds keep it.
        out.regularization_protected = true;
        Ok(out.with_checked_history(Some(history), &crate::record::counts(&[body])))
    })
}

/// `body` with each face cut along its own `chains` (the face, in `body`'s order, and curves on it
/// that meet end to end), keeping the regions the faces nearest `points` lie in
/// (`trim_faces_by_curves`): as [`trim_dropped_curves`], whose lines cut every face they drop onto.
pub(crate) fn trim_faces_by_curves(
    name: &str,
    body: &Body,
    chains: &[(usize, Vec<solidcraft_smlib::sweeps::Curve>)],
    points: &[Vec3],
    refusal: fn(solidcraft_smlib::Error) -> KernelError,
) -> Result<Body> {
    let points: Vec<[f64; 3]> = points.iter().map(|p| [p.x, p.y, p.z]).collect();
    crate::guard(name, || {
        let (target, order) = crate::splitface::tagged(name, body)?;
        let named = |face: usize| if order.faces.is_empty() { Some(face) } else { order.faces.iter().position(|&f| f == face) };
        let chains = chains
            .iter()
            .map(|(face, c)| named(*face).map(|f| (f, c.clone())).ok_or_else(|| KernelError::Invalid(format!("{name}: the body has no face {face}"))))
            .collect::<Result<Vec<_>>>()?;
        let result = target.trim_faces_by_curves(&chains, &points, crate::smlib_sweeps::curve_tolerance(body)).map_err(refusal)?;
        let (mut out, history) = crate::splitface::brought_back(name, body, &order, &result)?;
        // An authored boundary: later rebuilds keep it.
        out.regularization_protected = true;
        Ok(out.with_checked_history(Some(history), &crate::record::counts(&[body])))
    })
}

/// A dropped-curve trim's refusal in the user's words: curves that divide no face, and what
/// solidcore refuses with a reason of its own (a curve that lands on no face, a point to keep
/// on a cut line); anything else as SMLib's failure.
fn dropped_refusal(e: solidcraft_smlib::Error) -> KernelError {
    use solidcore_ops::Error as Ops;
    match e {
        solidcraft_smlib::Error::Refused(Ops::CurveDoesNotCut) => KernelError::Invalid(
            "a sketch curve, projected along the surface's normal, doesn't divide the surface: each curve must close, reach the surface's edges or end on another curve"
                .into(),
        ),
        solidcraft_smlib::Error::Refused(Ops::Unsupported(why)) => KernelError::Invalid(why.to_string()),
        e => crate::smlib_error("SMLib trim", e),
    }
}

/// The side of the tool each face of `body` (in its face order) lies on: the tool's field at a
/// point inside the face, on its surface and inside its trims (SMLib's
/// `CalculateAnInternalPoint`). Once the tool has cut the body each piece lies on one side, so
/// one such point says which.
fn face_sides(body: &Body, side: &ToolSide) -> Result<Vec<f64>> {
    let points = crate::splitface::inner_points(body)?;
    let sides: Vec<f64> = points.iter().map(|p| p.map_or(f64::NAN, |p| side.at(p))).collect();
    if sides.iter().any(|x| !x.is_finite()) {
        return Err(KernelError::Failed("trim: the side of a piece can't be told".into()));
    }
    Ok(sides)
}

/// For each point, the face of `body` nearest it by exact distance to the trimmed faces, however
/// far the point is ([`exact_nearest_faces`]). A pick the kernel can't measure fails the trim.
fn nearest_faces(body: &Body, at: &[Vec3], _region: &[usize]) -> Result<Vec<usize>> {
    exact_nearest_faces(body, at)?.into_iter().collect::<Option<_>>().ok_or_else(|| {
        match body.ops_body_result("trim", || KernelError::Invalid("trim: a mesh body has no exact faces".into())) {
            Err(why) => why,
            Ok(_) => KernelError::Failed("trim: the kernel can't measure the distance from a keep point to the surface's faces".into()),
        }
    })
}

/// For each point, the face of `body` nearest it by its exact distance, however far the point is
/// (the first of equals). `None` for a body without solidcore form, or a point the kernel can't
/// measure: the caller has the display triangles for those. An error only for a call stopped part
/// way ([`stopped_part_way`]), which says nothing of the body.
pub(crate) fn exact_nearest_faces(body: &Body, at: &[Vec3]) -> Result<Vec<Option<usize>>> {
    Ok(body.nearest_faces(at, None)?.into_iter().map(|f| f.map(|(_, face)| face)).collect())
}

/// Whether a solidcore call was stopped rather than refused: cancelled, made from inside another
/// kernel call, or out of the fuel its caller gave it.
pub(crate) fn stopped_part_way(e: &solidcore_ops::Error) -> bool {
    matches!(e, solidcore_ops::Error::Reentered | solidcore_ops::Error::Cancelled | solidcore_ops::Error::OutOfFuel { .. })
}

/// For each point, the face of `body` nearest it, by each face's exact closest point. A point as
/// near (within [`touch_of`]) a face of another region (`region`, each face's) as its nearest is
/// on the cut between them and refused, as the whole-sheet trim refuses it; equals in one region
/// (a point on a join the cut does not run along) pick the first.
fn closest_faces(body: &Body, at: &[Vec3], region: &[usize]) -> Result<Vec<usize>> {
    let tol = touch_of(body);
    let gaps = crate::distance::points_to_every_face(at, body)?.ok_or_else(unmeasured)?;
    gaps.iter()
        .map(|gaps| {
            if gaps.iter().any(|d| !d.is_finite()) {
                return Err(unmeasured());
            }
            let (face, d) = gaps.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).ok_or_else(unmeasured)?;
            if gaps.iter().enumerate().any(|(f, e)| region.get(f) != region.get(face) && *e - *d <= tol) {
                return Err(pick_on_the_cut());
            }
            Ok(face)
        })
        .collect()
}

/// A point to keep as near one region as another.
fn pick_on_the_cut() -> KernelError {
    KernelError::Invalid(format!("{}: pick a point inside the part to keep", solidcore_ops::trim::SHEET_PICK_ON_A_CUT))
}

/// Result of [`mutual_trim_extending_first`], over solidcore's body: kernel-api's value.
pub type SecondTrim = solidcraft_kernel_api::op_values::SecondTrim<Body>;

/// Whether the second surface of a mutual trim may be extended where it stops short of the first.
struct SecondRule {
    extend: bool,
    /// With `extend`, only over a gap of at most this much (mm) all along its side nearest the
    /// first, and at that side alone. `None` for any gap.
    cap: Option<f64>,
    /// The gap it was extended over, and the gap it was refused for, where there is a cap.
    closed: Cell<Option<f64>>,
    short: Cell<Option<f64>>,
}

impl SecondRule {
    fn new(extend: bool, cap: Option<f64>) -> Self {
        Self { extend, cap, closed: Cell::new(None), short: Cell::new(None) }
    }

    /// Refuses the second surface `b`, short of `first` (of its surface where it lies on `one`),
    /// where it may not be extended to it.
    fn check(&self, b: &Body, first: &Body, one: bool) -> Result<()> {
        if let Some(cap) = self.cap {
            let gap = second_edge_gap(b, first, one)?;
            if !(self.extend && within_gap(gap, cap)) {
                self.short.set(Some(gap));
                return Err(short_of("second"));
            }
            self.closed.set(Some(gap));
        }
        if self.extend { Ok(()) } else { Err(short_of("second")) }
    }

    /// The sides the second surface is extended at, where the first is at `sides`.
    fn sides(&self, sides: ShortSides) -> ShortSides {
        if self.cap.is_some() { ShortSides::Nearest } else { sides }
    }
}

/// Two surface bodies trimmed by each other, `a` keeping what `keep_a` says and `b` what `keep_b`
/// says. Each is cut where the other meets it, on every face it crosses: by the other's surface
/// (extended) when the other is one face, or several faces all on one surface (coplanar stitched
/// patches); else, when the other's faces lie on several surfaces (an extrude of several
/// segments, a sheet with a bent extension), by the other's whole sheet as it is, as Trim by a
/// cutting sheet cuts ([`trim_sheet_keep`]). Such a sheet that meets a surface only inside it,
/// without parting it, cuts it by the one surface, extended, of the faces that come to it, and is
/// refused where those lie on several ([`cut_by_face_inside`]). A surface that stops short of the other is extended to meet it
/// when `extend` is set, else that is an error: naturally, its side nearest the other, up to the
/// other's surface, or up to the other's sheet as it is once that is extended itself; and with
/// it every other side that comes to the other, chosen by how the surface cuts:
/// - One whose faces lie on one surface cuts with all of that surface, extended, so a side left
///   short leaves the other cut along a line with no edge on it: every side that heads toward such
///   a line is extended (an arch whose two ends both stop short of a floor comes down to it at
///   both, [`every_short_side`]). The nearest is left as it is where it would meet nothing and
///   another side does.
/// - One whose faces lie on several surfaces cuts only where it reaches: every side that heads
///   toward the other and comes down on it is extended ([`every_end`]).
///
/// One that ends on the other is kept whole. The results' histories are over `[a]` and `[b]`:
/// each face is the face it is a piece of, or an extension of.
pub fn mutual_trim(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, extend: bool) -> Result<(Body, Body)> {
    mutual_trim_noted(a, b, keep_a, keep_b, extend, ShortSides::Every).map(|(ta, tb, _)| (ta, tb))
}

/// [`mutual_trim`] with a surface that stops short extended at `sides`, and what came of its
/// sides besides the one nearest the other ([`every_short_side`], [`every_end`]): a
/// [`FurtherSide`] for those extended there or, where one can't be, left short, which a feature
/// shows as its warning ([`FurtherSide::note`]). With [`ShortSides::Nearest`] none is looked for.
///
/// A further end of a surface whose faces lie on several surfaces ([`every_end`]) can also be what
/// makes the trim fail: its cut ends inside the other surface, or it already touches the end by
/// which that one has to be extended. Where the trim fails with one extended, it is made with the
/// nearest sides alone, and the further ones are told as left short. The first failure stays where
/// that fails too. (Only a stop is passed on without that second try: the nearest sides alone are
/// what a trim always extended, so what they build stands.)
pub fn mutual_trim_noted(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend: bool,
    sides: ShortSides,
) -> Result<(Body, Body, Vec<FurtherSide>)> {
    trim_noted(a, b, keep_a, keep_b, extend, &SecondRule::new(extend, None), sides)
}

/// As [`mutual_trim_noted`], except `b` is extended only when its gap all along its nearest
/// boundary edge(s) is at most `max_second_gap` mm (`0.0` never extends `b`), and there alone.
/// Returns [`SecondTrim::Short`] with the measured gap when `b` stops short past that: of `a` as it
/// is once extended itself, where it can be.
pub fn mutual_trim_extending_first(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend_a: bool,
    max_second_gap: f64,
    sides: ShortSides,
) -> Result<SecondTrim> {
    if !max_second_gap.is_finite() || max_second_gap < 0.0 {
        return Err(KernelError::Invalid("maximum gap must be finite and non-negative".into()));
    }
    let second = SecondRule::new(max_second_gap > 0.0, Some(max_second_gap));
    match trim_noted(a, b, keep_a, keep_b, extend_a, &second, sides) {
        Ok((ta, tb, further)) => Ok(SecondTrim::Trimmed { a: ta, b: tb, further, extended_second: second.closed.get() }),
        Err(e) => match second.short.get() {
            Some(gap) if !work_stopped(&e) => Ok(SecondTrim::Short { gap }),
            _ => Err(e),
        },
    }
}

/// [`mutual_trim_noted`], the first surface extended with `extend`, the second as `second` says.
fn trim_noted(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend: bool,
    second: &SecondRule,
    sides: ShortSides,
) -> Result<(Body, Body, Vec<FurtherSide>)> {
    let mut further = Vec::new();
    let refused = match trimmed(a, b, keep_a, keep_b, extend, second, sides, &mut further) {
        Ok((ta, tb)) => return Ok((ta, tb, further)),
        Err(e) => e,
    };
    if work_stopped(&refused) || further.iter().all(|side| side.left_short.is_some()) {
        return Err(refused);
    }
    // The second try is judged by its own gaps; the first one's stands where that fails too.
    let short = second.short.take();
    second.closed.set(None);
    match trimmed(a, b, keep_a, keep_b, extend, second, ShortSides::Nearest, &mut Vec::new()) {
        Ok((ta, tb)) => {
            let why = format!("extended there too, the two can't be trimmed by each other: {}", said(&refused));
            for side in further.iter_mut().filter(|side| side.left_short.is_none()) {
                side.left_short = Some(why.clone());
            }
            Ok((ta, tb, further))
        }
        Err(e) if work_stopped(&e) => Err(e),
        Err(_) => {
            second.short.set(short);
            Err(refused)
        }
    }
}

/// What an earlier cut left of the surface `sheet` (`part`, or `sheet` itself where none has been
/// made), cut by `tool` as [`mutual_trim_noted`] cuts it, keeping what `keep` says: one step of a
/// trim of several surfaces, each cut by every other in turn (#41914). `sheet` is asked whether it
/// reaches the tool, not `part`: where it does, a part the tool passes by stays as it is, as the cut
/// runs through what is already gone, less its pieces on the other side of the tool than the one
/// point to keep. Where it does not, `part` and the tool are trimmed as two surfaces are
/// (`keep_tool` is what the tool keeps), and the `bool` says so: `part` may then be extended past
/// an earlier cut. Last, what came of the further sides of `part` (the first) and of `tool`,
/// extended at `sides` there. The result's history is over `[part]`.
pub fn mutual_trim_part(
    part: &Body,
    sheet: &Body,
    tool: &Body,
    keep: TrimKeep,
    keep_tool: TrimKeep,
    extend: bool,
    sides: ShortSides,
) -> Result<(Body, bool, Vec<FurtherSide>)> {
    for x in [part, sheet, tool] {
        x.require_brep("trim")?;
        if !x.is_surface() {
            return Err(KernelError::Invalid("a mutual trim takes surfaces, not solids".into()));
        }
    }
    check_keep(&keep)?;
    let on_tool = SplitTool::Face { body: tool, face: 0 };
    let one = on_one_surface(tool);
    if part.face_count() == 1 && tool.face_count() == 1 {
        let met = relation(part, &on_tool)?;
        if !matches!(met, Relation::Short) {
            return Ok((acted(part, &on_tool, met, keep, extend, "first")?, false, Vec::new()));
        }
    } else {
        match meet(part, tool, one, keep, "first")? {
            Meet::Cut(cut) => return Ok((*cut, false, Vec::new())),
            Meet::Ends => return Ok((whole(part), false, Vec::new())),
            Meet::Reaches | Meet::Short => {}
        }
    }
    if !matches!(miss(sheet, tool, one)?, Miss::None) {
        let (cut, _, further) = mutual_trim_noted(part, tool, keep, keep_tool, extend, sides)?;
        return Ok((cut, true, further));
    }
    let dropped = match (one, keep) {
        (true, TrimKeep::Side(p)) => dropped_of(&side_kept(sheet, part, &on_tool, p)?)?,
        _ => Vec::new(),
    };
    Ok((if dropped.is_empty() { whole(part) } else { crate::surfaces::faces_taken_away(part, &dropped)? }, false, Vec::new()))
}

/// The surfaces `a` and `b`, the one that stops short of the other extended to meet it as
/// [`mutual_trim_noted`] extends it at `sides` (what `keep_a` and `keep_b` keep says only which
/// lines the other one is cut along), and neither cut: `None` for one that needs no extending, or
/// can't be extended. Last, what came of the further sides. The histories are over `[a]` and `[b]`.
pub fn extended_to_meet(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, sides: ShortSides) -> Result<([Option<Body>; 2], Vec<FurtherSide>)> {
    let none = ([None, None], Vec::new());
    let (of_a, of_b) = match (miss(a, b, on_one_surface(b)), miss(b, a, on_one_surface(a))) {
        (Ok(of_a), Ok(of_b)) => (of_a, of_b),
        (Err(e), _) | (_, Err(e)) if work_stopped(&e) => return Err(e),
        // How they meet can't be told: the cuts say why.
        _ => return Ok(none),
    };
    let short = |own: Miss, other: Miss| own == Miss::Short || (own == Miss::Beside && other == Miss::None);
    let (a_short, b_short) = (short(of_a, of_b), short(of_b, of_a));
    if !a_short && !b_short {
        return Ok(none);
    }
    match mutual_trim_noted(a, b, keep_a, keep_b, true, sides) {
        Ok((ta, tb, further)) => Ok(([a_short.then_some(ta), b_short.then_some(tb)], further)),
        Err(e) if work_stopped(&e) => Err(e),
        Err(_) => Ok(none),
    }
}

/// Two surfaces of a trim of several, each given as what all the cuts kept of it, the sheet that was
/// cut (extended, where it was) and the sheet as it was drawn; and each part that no longer reaches
/// the other surface extended to it at an end of its own (#42906). A whole surface can reach another
/// by an end that is then cut away: an arch over a floor, one end long and one short, cut by a wall,
/// with the short half kept. A cut made after that passes the part by, as it does one the other
/// crosses only where it is gone (#41914), so what is asked here is whether the part has an end left
/// to run on ([`own_end_grown`]).
///
/// Each is extended up to the other's surface and kept only where it comes down on the other sheet,
/// or on that sheet extended to meet it, whichever part of it is kept ([`far_ends`]). `None` for a
/// part that reaches the other, has no such end, or can't be extended; the last is told, with why.
/// (An end of a part that reaches the other is not asked: an arch cut off at a floor and at a wall
/// leaning over it heads round toward the wall too, from past the floor.)
/// Where the `bool` is set it is the sheet as drawn that is extended at that end, not the part: all
/// the cuts are then to be made in it. Nothing is cut again here: an extension can run through a
/// third surface. The histories are over the part, or the sheet as drawn.
pub fn kept_ends_to_meet(a: [&Body; 3], b: [&Body; 3]) -> Result<([Option<(Body, bool)>; 2], Vec<FurtherSide>)> {
    let (sheet_a, sheet_b) = (a[1], b[1]);
    let (one_a, one_b) = (on_one_surface(sheet_a), on_one_surface(sheet_b));
    let (of_a, of_b) = (miss(a[0], sheet_b, one_b)?, miss(b[0], sheet_a, one_a)?);
    let short = |own: Miss, other: Miss| own == Miss::Short || (own == Miss::Beside && other == Miss::None);
    let (a_short, b_short) = (short(of_a, of_b), short(of_b, of_a));
    if !a_short && !b_short {
        return Ok(([None, None], Vec::new()));
    }
    let (to_a, to_b) = (Reached { one: one_a, sheets: vec![sheet_a.clone()] }, Reached { one: one_b, sheets: vec![sheet_b.clone()] });
    // The surface whose target is one surface goes first, as in [`trimmed`]: extending the other
    // doesn't move that target.
    let (to_a, to_b) = if one_b || !one_a {
        let to_a = to_a.and(far_ends([sheet_a, a[2]], &to_b, false)?);
        let more = far_ends([sheet_b, b[2]], &to_a, false)?;
        (to_a, to_b.and(more))
    } else {
        let to_b = to_b.and(far_ends([sheet_b, b[2]], &to_a, false)?);
        let more = far_ends([sheet_a, a[2]], &to_b, false)?;
        (to_a.and(more), to_b)
    };
    let mut told = Vec::new();
    let mut meets = |of: [&Body; 3], is_short: bool, to: &Reached, surface: &'static str| -> Result<Option<(Body, bool)>> {
        let end = if is_short { own_end_grown(of, to)? } else { None };
        let Some(end) = end else { return Ok(None) };
        Ok(match end.grown {
            Ok(extended) => Some(extended),
            Err(why) => {
                told.push(FurtherSide { surface, at: Some(end.at), left_short: Some(why), nearest_let_go: false, there: OtherThere::Uncut });
                None
            }
        })
    };
    let grown = [meets(a, a_short, &to_b, "first")?, meets(b, b_short, &to_a, "second")?];
    Ok((grown, told))
}

/// What a part is extended to ([`kept_ends_to_meet`]): a sheet, first as it was cut, then extended
/// at each end by which it heads toward the part's surface.
struct Reached {
    /// Whether its faces lie on one surface: the part is then extended up to that, extended.
    one: bool,
    sheets: Vec<Body>,
}

impl Reached {
    fn and(mut self, extended: Vec<Body>) -> Self {
        self.sheets.extend(extended);
        self
    }

    /// `part` extended at its edges with middles `at` until it ends on one of the sheets, `None`
    /// where it passes them all, or the first refusal.
    fn meet(&self, part: &Body, at: &[Vec3]) -> Result<Option<Body>> {
        let (mut refused, mut passed) = (None, false);
        // Up to one surface the extension is the same for each of the sheets on it.
        let up_to = self.sheets.iter().take(if self.one { 1 } else { usize::MAX });
        for sheet in up_to {
            let landing = if self.one { &self.sheets[..] } else { std::slice::from_ref(sheet) };
            // A sheet that meets the part elsewhere already, or whose edge the part comes to, is not
            // extended up to as it is: up to the surface of one of its faces then. Nor is one the part
            // would only pass beside ([`crate::surface_extend::extend_onto_body`]): no joint there.
            if !self.one {
                match crate::surface_extend::extend_onto_body(part, at, &natural(ExtendLimit::UpToBody(sheet))) {
                    Ok(body) => return Ok(Some(body)),
                    Err(e) if work_stopped(&e) => return Err(e),
                    Err(e) => refused = refused.or(Some(continued_not(&e))),
                }
            }
            let mut nearest: Option<(f64, Body)> = None;
            for face in 0..if self.one { 1 } else { sheet.face_count() } {
                let tool = SplitTool::Face { body: sheet, face };
                let body = match crate::extend_surface(part, at, &natural(ExtendLimit::UpTo(&tool))) {
                    Ok(body) => body,
                    Err(e) if work_stopped(&e) => return Err(e),
                    Err(e) => {
                        refused = refused.or(Some(continued_not(&e)));
                        continue;
                    }
                };
                passed = true;
                let gap = Gap::Surface(ToolSide::of(&tool, part)?);
                for sheet in landing {
                    if lands_on(&body, part, &Target { one: true, tool: &tool, sheet }, &gap)? {
                        let area = crate::measure(&body)?.area;
                        if nearest.as_ref().is_none_or(|(least, _)| area < *least) {
                            nearest = Some((area, body));
                        }
                        break;
                    }
                }
            }
            if let Some((_, body)) = nearest {
                return Ok(Some(body));
            }
        }
        if passed { Ok(None) } else { Err(refused.unwrap_or_else(unmeasured)) }
    }

    /// How far a point is from the sheet, as [`Target::gap`] has it, seen from `x`.
    fn gap(&self, x: &Body) -> Result<Option<Gap<'_>>> {
        let Some(sheet) = self.sheets.first() else { return Ok(None) };
        let tool = SplitTool::Face { body: sheet, face: 0 };
        Ok(Some(if self.one { Gap::Surface(ToolSide::of(&tool, x)?) } else { Gap::Sheet(sheet, (0..sheet.face_count()).collect()) }))
    }
}

/// The refusal of an end that can't be extended.
fn continued_not(e: &KernelError) -> KernelError {
    KernelError::Invalid(format!("it can't be continued to the other: {}", said(e)))
}

/// `sheet` extended to `to` at each end by which it heads toward it ([`heads_toward`]), one at a
/// time; an end that can't be extended is left out. Where the sheet has been extended elsewhere and
/// can't be again, the sheet as `drawn` is ([`own_end_grown`]). Up to one surface, wherever that is
/// met, unless `landing`: the other can still be extended to there.
fn far_ends([sheet, drawn]: [&Body; 2], to: &Reached, landing: bool) -> Result<Vec<Body>> {
    let Some(gap) = to.gap(sheet)? else { return Ok(Vec::new()) };
    let (rim, record) = (boundary(sheet)?, crate::native::shared_brep_record(sheet)?);
    let extend = |body: &Body, at: &[Vec3]| match to.sheets.first() {
        Some(up_to) if to.one && !landing => {
            let tool = SplitTool::Face { body: up_to, face: 0 };
            crate::extend_surface(body, at, &natural(ExtendLimit::UpTo(&tool))).map(Some)
        }
        _ => to.meet(body, at),
    };
    let mut extended = Vec::new();
    for side in other_sides(&rim, &[], &gap)? {
        let Some(at) = heading_side(sheet, &rim, &record, &side, &gap)? else { continue };
        let mut made = extend(sheet, &at);
        if made.as_ref().is_err_and(|e| !work_stopped(e)) && own_edges(drawn, &at)? {
            made = extend(drawn, &at);
        }
        match made {
            Ok(body) => extended.extend(body),
            Err(e) if work_stopped(&e) => return Err(e),
            Err(_) => {}
        }
    }
    Ok(extended)
}

/// `sheet` (`drawn` before it was first extended) extended to `other` at each end by which it heads
/// toward it and comes down on it, one at a time: what a sheet of several faces has yet to cut
/// `other` by in a trim of several (#42906). It cuts only where it reaches, so an end left short
/// because another end reaches `other` cuts nothing. None for a sheet on one surface, which cuts with
/// all of that, extended. The histories are over the sheet, or the sheet as drawn.
pub fn further_ends(sheet: &Body, drawn: &Body, other: &Body) -> Result<Vec<Body>> {
    if on_one_surface(sheet) {
        return Ok(Vec::new());
    }
    far_ends([sheet, drawn], &Reached { one: on_one_surface(other), sheets: vec![other.clone()] }, true)
}

/// The middles of the edges of `side` (places in `rim`, the boundary of `x`), where one of them
/// heads toward what `gap` measures ([`heads_toward`]).
fn heading_side(x: &Body, rim: &Boundary, record: &solidcore_record::brep::Brep, side: &[usize], gap: &Gap) -> Result<Option<Vec<Vec3>>> {
    let edges = || side.iter().filter_map(|k| Some((rim.edges.get(*k)?.0, *rim.edge_ids.get(*k)?)));
    for (mid, edge) in edges() {
        if heads_toward(x, record, edge, mid, gap)? {
            return Ok(Some(edges().map(|(mid, _)| mid).collect()));
        }
    }
    Ok(None)
}

/// Whether every point of `at` lies on a boundary edge of `sheet`.
fn own_edges(sheet: &Body, at: &[Vec3]) -> Result<bool> {
    let sides = boundary(sheet)?.ids;
    if sides.is_empty() {
        return Ok(false);
    }
    for p in at {
        if distance_to(*p, sheet, crate::distance::Members::Edges(&sides))? > touch_of(sheet) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// An end of a part left by the cuts that is short of another surface ([`own_end_grown`]).
struct OwnEnd {
    /// The middle of its first edge.
    at: Vec3,
    /// The part extended there, or (`true`) the sheet as drawn; or why neither can be.
    grown: std::result::Result<(Body, bool), String>,
}

/// `part`, what the cuts left of `sheet`, extended to `to` at the nearest of its ends that is
/// `sheet`'s own (its edges lie on `sheet`'s boundary, so no cut made them), shares no corner with a
/// cut (a side that does runs along the part up to that cut, and extending it widens the part rather
/// than running it on) and heads toward the target ([`heads_toward`]). Where the part can't be
/// extended there, the sheet as `drawn` is: one round a cylinder that was extended at its other end
/// already has less of a turn left to run on in, though that end is cut away. Where neither can, the
/// next end is tried, and the first one's reason stands. `None` where there is no such end, or
/// nothing of `sheet` was cut away.
///
/// It is told too where such an end would pass the other, and where a side left because it runs into a
/// cut would have come down on the other as it is.
fn own_end_grown([part, sheet, drawn]: [&Body; 3], to: &Reached) -> Result<Option<OwnEnd>> {
    let Some(gap) = to.gap(part)? else { return Ok(None) };
    let (rim, record) = (boundary(part)?, crate::native::shared_brep_record(part)?);
    let mut own = Vec::with_capacity(rim.edges.len());
    for (mid, _) in &rim.edges {
        own.push(own_edges(sheet, std::slice::from_ref(mid))?);
    }
    let cut_corners: Vec<u32> = rim.edges.iter().zip(&own).filter(|(_, own)| !**own).flat_map(|((_, ends), _)| *ends).collect();
    if cut_corners.is_empty() {
        return Ok(None);
    }
    let mut refused: Option<OwnEnd> = None;
    let mut left = |at: Vec3, why: String| {
        refused.get_or_insert(OwnEnd { at, grown: Err(why) });
    };
    let mut beside_cuts = Vec::new();
    for side in other_sides(&rim, &[], &gap)? {
        if !side.iter().all(|k| own.get(*k).copied().unwrap_or(false)) {
            continue;
        }
        let Some(middles) = heading_side(part, &rim, &record, &side, &gap)? else { continue };
        let Some(at) = middles.first().copied() else { continue };
        if side.iter().filter_map(|k| rim.edges.get(*k)).any(|(_, ends)| ends.iter().any(|v| cut_corners.contains(v))) {
            beside_cuts.push((at, middles));
            continue;
        }
        let mut met = to.meet(part, &middles).map(|body| body.map(|body| (body, false)));
        if met.as_ref().is_err_and(|e| !work_stopped(e)) && own_edges(drawn, &middles)? {
            let again = to.meet(drawn, &middles).map(|body| body.map(|body| (body, true)));
            met = again.or_else(|e| if work_stopped(&e) { Err(e) } else { met });
        }
        match met {
            Ok(Some(met)) => return Ok(Some(OwnEnd { at, grown: Ok(met) })),
            Ok(None) => left(at, "extended there, it would meet the other's surface only past the end of the other".into()),
            Err(e) if work_stopped(&e) => return Err(e),
            Err(e) => left(at, said(&e)),
        }
    }
    let as_it_is = Reached { one: to.one, sheets: to.sheets.iter().take(1).cloned().collect() };
    for (at, middles) in beside_cuts {
        match as_it_is.meet(part, &middles) {
            Ok(Some(_)) => left(at, "a cut runs into it, so the surface can't be continued there on its own".into()),
            Err(e) if work_stopped(&e) => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    Ok(refused)
}

/// Whether a surface misses another ([`miss`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Miss {
    /// It is cut by the other, or touches it.
    None,
    /// It stops short of it.
    Short,
    /// It reaches the surface of the other's nearest face, but not the other itself, which stops
    /// short of it ([`Meet::Reaches`]).
    Beside,
}

/// Whether `x` misses `other`, as [`meet`] judges it but with nothing cut or kept: by the
/// surface of `other`, extended, where it lies on one (`one`), else by `other`'s faces as they are.
fn miss(x: &Body, other: &Body, one: bool) -> Result<Miss> {
    if one {
        return Ok(match face_meet(x, &SplitTool::Face { body: other, face: 0 }, false)? {
            FaceMeet::Short => Miss::Short,
            FaceMeet::Split(_) | FaceMeet::Ends => Miss::None,
        });
    }
    let mut nearest: Option<(f64, usize)> = None;
    for (face, (gap, _)) in gaps(x, other)?.into_iter().enumerate() {
        if nearest.is_none_or(|(d, _)| gap < d) {
            nearest = Some((gap, face));
        }
    }
    let (gap, face) = nearest.ok_or_else(unmeasured)?;
    if gap <= touch_of(x) {
        return Ok(Miss::None);
    }
    Ok(match face_meet(x, &SplitTool::Face { body: other, face }, true)? {
        FaceMeet::Short => Miss::Short,
        FaceMeet::Split(_) | FaceMeet::Ends => Miss::Beside,
    })
}

/// For each face of `sheet`, its exact distance from `x`, and the point of `x` nearest it.
fn gaps(x: &Body, sheet: &Body) -> Result<Vec<(f64, Vec3)>> {
    let own: Vec<usize> = (0..x.face_count()).collect();
    let mut gaps = Vec::with_capacity(sheet.face_count());
    for face in 0..sheet.face_count() {
        let c = crate::distance::faces_closest(x, &own, sheet, &[face])?.ok_or_else(unmeasured)?;
        if !c.distance.is_finite() {
            return Err(unmeasured());
        }
        gaps.push((c.distance, c.from));
    }
    Ok(gaps)
}

/// [`trim_noted`] at `sides`, once; `told` is given what came of the further sides, also of
/// those extended before a failure.
fn trimmed(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend: bool,
    second: &SecondRule,
    sides: ShortSides,
    told: &mut Vec<FurtherSide>,
) -> Result<(Body, Body)> {
    for (x, name) in [(a, "first"), (b, "second")] {
        x.require_brep("trim")?;
        if !x.is_surface() {
            return Err(KernelError::Invalid(format!("the {name} body is a solid: a mutual trim takes two surfaces")));
        }
    }
    check_keep(&keep_a)?;
    check_keep(&keep_b)?;
    if std::ptr::eq(a, b) {
        return Err(KernelError::Invalid("a surface cannot trim itself".into()));
    }
    if a.face_count() == 1 && b.face_count() == 1 {
        let (ta, tb, further) = mutual_trim_faces(a, b, keep_a, keep_b, extend, second, sides)?;
        told.extend(further);
        return Ok((ta, tb));
    }
    let (one_a, one_b) = (on_one_surface(a), on_one_surface(b));
    let (ma, mb) = (meet(a, b, one_b, keep_a, "first")?, meet(b, a, one_a, keep_b, "second")?);
    // A surface that reaches the surface of the sheet's face nearest it, while the sheet is cut
    // or ended on by the surface (extended) of the first, is the one that stops short: the sheet
    // only needs the first's surface, which it meets.
    let short = |m: &Meet, of_other: &Meet| matches!(m, Meet::Reaches) && matches!(of_other, Meet::Cut(_) | Meet::Ends);
    let (a_short, b_short) = (short(&ma, &mb), short(&mb, &ma));
    let ma = if a_short { Meet::Short } else { ma };
    let mb = if b_short { Meet::Short } else { mb };
    if matches!(ma, Meet::Short) && !extend {
        return Err(short_of("first"));
    }
    // A second surface that may only close a small gap is measured against the first as that is
    // once extended, which then goes first. Where the first can't be extended because the second
    // is short of it too, the gap between them as they are decides.
    let (mut grown_a, mut mb, mut one_grown) = (None, mb, one_a);
    if second.cap.is_some() && matches!(ma, Meet::Short) {
        let before = told.len();
        match reach(a, &ma, b, one_b, b, sides, "first", told) {
            Ok(Some(g)) => {
                one_grown = on_one_surface(&g.body);
                mb = meet(b, &g.body, one_grown, keep_b, "second")?;
                grown_a = Some(g);
            }
            Ok(None) => {}
            Err(KernelError::Invalid(_)) if matches!(mb, Meet::Short) => told.truncate(before),
            Err(e) => return Err(e),
        }
    }
    let met_grown = grown_a.is_some();
    if matches!(mb, Meet::Short) {
        second.check(b, grown_a.as_ref().map_or(a, |g| &g.body), one_grown)?;
    }
    let sides_b = second.sides(sides);
    // A surface short of one surface is extended up to that surface, which nothing here changes;
    // one short of a sheet, up to that sheet as it is once extended itself. So the surface whose
    // tool is one surface goes first (`a` when both are sheets).
    let a_first = met_grown || one_b || !one_a;
    let (ea, eb) = if a_first {
        let ea = if met_grown { grown_a } else { reach(a, &ma, b, one_b, b, sides, "first", told)? };
        let now = ea.as_ref().map_or(a, |g| &g.body);
        let eb = reach(b, &mb, if met_grown { now } else { a }, one_grown, now, sides_b, "second", told)?;
        (ea, eb)
    } else {
        let eb = reach(b, &mb, a, one_a, a, sides_b, "second", told)?;
        let ea = reach(a, &ma, b, one_b, eb.as_ref().map_or(b, |g| &g.body), sides, "first", told)?;
        (ea, eb)
    };
    let ta = kept(a, ma, ea.as_ref().map(|g| &g.body), eb.as_ref().map(|g| &g.body), keep_a, "first")?;
    let tb = kept(b, mb, eb.as_ref().map(|g| &g.body), ea.as_ref().map(|g| &g.body), keep_b, "second")?;
    // Each grown surface that lies on one surface is grown on at every other side of it the other
    // is cut along (#36215): toward what it grew to, the other's surface or the other's sheet as it
    // stood then. The other's cut is by this one's surface (extended), which growing it elsewhere
    // does not move, so it stands. One on several surfaces cut the other only where it reaches,
    // and was grown at every end already ([`reach`]).
    let (sheet_a, sheet_b) = if a_first { (b, ea.as_ref().map_or(a, |g| &g.body)) } else { (eb.as_ref().map_or(b, |g| &g.body), a) };
    let to_b = SplitTool::Face { body: b, face: 0 };
    let (ta, tb, further_a, grown_a) = match &ea {
        Some(g) if one_a => {
            let (ta, tb, fa) = every_short_side(a, g, &Target { one: one_b, tool: &to_b, sheet: sheet_a }, b, tb, None, sides, "first")?;
            (ta, tb, fa, None)
        }
        None if one_a => {
            let target_a = Target { one: one_b, tool: &to_b, sheet: sheet_a };
            let trim_a = |ext: &Body| -> Result<Body> {
                match meet(ext, b, one_b, keep_a, "first")? {
                    Meet::Cut(cut) => Ok(*cut),
                    Meet::Ends => Ok(whole(ext)),
                    Meet::Reaches | Meet::Short => Err(short_of("first")),
                }
            };
            extend_crossing_short_sides(a, ta, &target_a, b, tb, &trim_a, None, extend, sides, "first")?
        }
        _ => (ta, tb, None, None),
    };
    let a_base = grown_a.as_ref().unwrap_or(a);
    let sheet_b_eff = if grown_a.is_some() { a_base } else { sheet_b };
    let to_a_eff = SplitTool::Face { body: a_base, face: 0 };
    let (tb, ta, further_b, _) = match &eb {
        Some(g) if one_b => {
            let (tb, ta, fb) =
                every_short_side(b, g, &Target { one: one_a, tool: &to_a_eff, sheet: sheet_b_eff }, a_base, ta, None, sides_b, "second")?;
            (tb, ta, fb, None)
        }
        None if one_b => {
            let target_b = Target { one: one_a, tool: &to_a_eff, sheet: sheet_b_eff };
            let trim_b = |ext: &Body| -> Result<Body> {
                match meet(ext, a_base, one_a, keep_b, "second")? {
                    Meet::Cut(cut) => Ok(*cut),
                    Meet::Ends => Ok(whole(ext)),
                    Meet::Reaches | Meet::Short => Err(short_of("second")),
                }
            };
            extend_crossing_short_sides(b, tb, &target_b, a_base, ta, &trim_b, None, second.extend, sides_b, "second")?
        }
        _ => (tb, ta, None, None),
    };
    told.extend(further_a.into_iter().chain(further_b));
    Ok((ta, tb))
}

/// [`mutual_trim`] of two one-face surfaces, by the rule the multi-face path keeps: a surface
/// short of the other is grown up to it first, and the other is then cut by it as grown (a
/// B-spline grown is no longer the surface it was, so the other is cut where the grown one
/// actually crosses it), grown on at every other side the other is cut along
/// ([`every_short_side`]). Two that both reach are each cut by the other as it is. An extended
/// face is the face it was ([`crate::extend_surface`]), so the grown surface is still one face.
fn mutual_trim_faces(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend: bool,
    second: &SecondRule,
    sides: ShortSides,
) -> Result<(Body, Body, Vec<FurtherSide>)> {
    let on_a = SplitTool::Face { body: b, face: 0 };
    let on_b = SplitTool::Face { body: a, face: 0 };
    let ra = relation(a, &on_a)?;
    if matches!(ra, Relation::Short) {
        let ga = grown(a, &on_a, extend, "first")?;
        let recut = |g: &Body| {
            let on_g = SplitTool::Face { body: g, face: 0 };
            let r = relation(b, &on_g)?;
            if matches!(r, Relation::Short) {
                second.check(b, g, true)?;
            }
            acted(b, &on_g, r, keep_b, second.extend, "second")
        };
        let tb = recut(&ga.body)?;
        let (ga, tb, further) = every_short_side(a, &ga, &Target { one: true, tool: &on_a, sheet: b }, b, tb, Some(&recut), sides, "first")?;
        return Ok((ga, tb, further.into_iter().collect()));
    }
    let rb = relation(b, &on_b)?;
    if matches!(rb, Relation::Short) {
        second.check(b, a, true)?;
        let gb = grown(b, &on_b, second.extend, "second")?;
        let ta = cut_by(a, &SplitTool::Face { body: &gb.body, face: 0 }, keep_a, extend, "first")?;
        let recut = |g: &Body| cut_by(a, &SplitTool::Face { body: g, face: 0 }, keep_a, extend, "first");
        let (gb, ta, further) =
            every_short_side(b, &gb, &Target { one: true, tool: &on_b, sheet: a }, a, ta, Some(&recut), second.sides(sides), "second")?;
        return Ok((ta, gb, further.into_iter().collect()));
    }
    let ta = acted(a, &on_a, ra, keep_a, extend, "first")?;
    let tb = acted(b, &on_b, rb, keep_b, second.extend, "second")?;
    let mut further = Vec::new();
    let trim_a = |ext: &Body| cut_by(ext, &on_a, keep_a, false, "first");
    let recut_b = |ext: &Body| cut_by(b, &SplitTool::Face { body: ext, face: 0 }, keep_b, false, "second");
    let (ta, tb, fa, grown_a) =
        extend_crossing_short_sides(a, ta, &Target { one: true, tool: &on_a, sheet: b }, b, tb, &trim_a, Some(&recut_b), extend, sides, "first")?;
    further.extend(fa);
    let a_base = grown_a.as_ref().unwrap_or(a);
    let on_b_eff = SplitTool::Face { body: a_base, face: 0 };
    let trim_b = |ext: &Body| cut_by(ext, &on_b_eff, keep_b, false, "second");
    let recut_a = |ext: &Body| -> Result<Body> {
        let cut = cut_by(a_base, &SplitTool::Face { body: ext, face: 0 }, keep_a, false, "first")?;
        Ok(match &grown_a {
            Some(ga) => compose_history(cut, ga, a),
            None => cut,
        })
    };
    let (tb, ta, fb, _) = extend_crossing_short_sides(
        b,
        tb,
        &Target { one: true, tool: &on_b_eff, sheet: a_base },
        a_base,
        ta,
        &trim_b,
        Some(&recut_a),
        second.extend,
        second.sides(sides),
        "second",
    )?;
    further.extend(fb);
    Ok((ta, tb, further))
}

/// Whether every face of surface `x` lies on the surface of its first face (one face, or
/// coplanar stitched patches), by the exact surfaces: the same analytic surface within a
/// millionth of its size inside its box, or the same exact surface definition.
fn on_one_surface(x: &Body) -> bool {
    lie_on_surface_of(x, 0, 1..x.face_count())
}

/// Whether the faces `others` of `x` lie on the surface of its face `face`, as [`on_one_surface`]
/// tells it.
fn lie_on_surface_of(x: &Body, face: usize, others: impl IntoIterator<Item = usize>) -> bool {
    let tol = touch_of(x);
    let region = x.outline_bounds();
    let first = (crate::face_surface_kind(x, face), x.face_exact(face));
    others.into_iter().all(|k| match (&first, crate::face_surface_kind(x, k)) {
        // A lemon (a turned barrel's side, #34092) is compared by its exact surface, as it was
        // before it was read as a torus.
        ((crate::FaceSurfaceKind::Analytic(s0), _), crate::FaceSurfaceKind::Analytic(sk)) if !s0.is_lemon() && !sk.is_lemon() => {
            crate::same_surface(s0, &sk, tol, &region)
        }
        ((_, Some(e0)), _) => x.face_exact(k).is_some_and(|ek| crate::same_exact_surface(e0, &ek, tol)),
        _ => false,
    })
}

/// How a surface of a mutual trim meets the other when either has several faces ([`meet`]).
enum Meet {
    /// The other cuts it: what its picks keep of it.
    Cut(Box<Body>),
    /// It ends on the other, uncut.
    Ends,
    /// It reaches the surface of the other's face nearest it, but the other, a sheet whose faces
    /// lie on several surfaces, stops short of it.
    Reaches,
    /// It stops short of the other.
    Short,
}

/// How `x` (the `name` surface) meets `other`, from the exact geometry, when either has several
/// faces. Where `other` lies on one surface (`one`): cut where that surface, extended, crosses
/// it, keeping what `keep` says; ending on it; or short of it ([`face_meet`]). Else as
/// [`sheet_meet`] says.
fn meet(x: &Body, other: &Body, one: bool, keep: TrimKeep, name: &str) -> Result<Meet> {
    if one {
        let tool = SplitTool::Face { body: other, face: 0 };
        return Ok(match face_meet(x, &tool, false)? {
            FaceMeet::Split(split) => Meet::Cut(Box::new(keep_cut(x, &split, &tool, keep)?)),
            FaceMeet::Ends => Meet::Ends,
            FaceMeet::Short => Meet::Short,
        });
    }
    sheet_meet(x, other, keep, name)
}

/// How `x` (the `name` surface) meets `sheet`, a surface whose faces lie on several surfaces: cut
/// where the whole sheet parts it, keeping what `keep` says. Where it parts nothing, their
/// faces' exact closest points say whether they touch. Touching, the sheet either meets `x` only
/// inside it (a face of the sheet touches `x` off its boundary edges, [`touches_inside`]), which
/// is refused unless one surface of the sheet, extended, cuts `x` there ([`cut_by_face_inside`]),
/// or `x` ends on it (every face of the sheet touches `x` only on its boundary, at a corner or
/// along an edge). Apart, `x` stops short, unless it reaches the surface (extended) of
/// the sheet's face nearest it, where the sheet is the one short of `x`.
fn sheet_meet(x: &Body, sheet: &Body, keep: TrimKeep, name: &str) -> Result<Meet> {
    if let Some(cut) = sheet_trim(x, sheet, keep)? {
        return Ok(Meet::Cut(Box::new(cut)));
    }
    let gaps = gaps(x, sheet)?;
    let touch = touch_of(x);
    let rim = boundary(x)?;
    let mut nearest: Option<(f64, usize)> = None;
    for (face, (gap, on_x)) in gaps.iter().enumerate() {
        if *gap <= touch && touches_inside(x, &rim, sheet, face, *on_x)? {
            if let Some(cut) = cut_by_face_inside(x, &rim, sheet, &gaps, keep)? {
                return Ok(Meet::Cut(Box::new(cut)));
            }
            return Err(KernelError::Invalid(format!(
                "the other surface meets the {name} surface only inside it and does not cut it through: make it reach across the {name} surface, or end on its edge"
            )));
        }
        if nearest.is_none_or(|(d, _)| *gap < d) {
            nearest = Some((*gap, face));
        }
    }
    let (gap, face) = nearest.ok_or_else(unmeasured)?;
    if gap <= touch {
        return Ok(Meet::Ends);
    }
    Ok(match face_meet(x, &SplitTool::Face { body: sheet, face }, true)? {
        FaceMeet::Short => Meet::Short,
        FaceMeet::Split(_) | FaceMeet::Ends => Meet::Reaches,
    })
}

/// `x` cut by a sheet of several surfaces that ends inside it, where only faces on one surface of
/// the sheet come to `x` (`gaps`, each face's from `x`), each of them inside it: the sheet's other
/// faces have no part in how the two meet, so `x` is cut by that surface, extended, as it is by a
/// sheet of those faces alone (#46226: a plate narrower than the wall it crosses, stitched to the
/// walls of a pocket beside that). `keep` picks connected regions, as it does where the whole sheet
/// cuts. `None` where faces on several surfaces come to `x` (none of them alone says where the cut
/// runs on), where one comes only to its boundary, or where the surface does not part `x`, can't be
/// continued across it, only touches it along a line, or cuts it along a line of its own that the
/// sheet comes to nowhere (the far leg of a channel, [`crosses_where_met`]).
fn cut_by_face_inside(x: &Body, rim: &Boundary, sheet: &Body, gaps: &[(f64, Vec3)], keep: TrimKeep) -> Result<Option<Body>> {
    let touch = touch_of(x);
    let met: Vec<(usize, Vec3)> = gaps.iter().enumerate().filter(|(_, (gap, _))| *gap <= touch).map(|(face, (_, on_x))| (face, *on_x)).collect();
    let Some(&(face, _)) = met.first() else { return Ok(None) };
    if !lie_on_surface_of(sheet, face, met.iter().skip(1).map(|(k, _)| *k)) {
        return Ok(None);
    }
    for &(k, on_x) in &met {
        if !touches_inside(x, rim, sheet, k, on_x)? {
            return Ok(None);
        }
    }
    let tool = SplitTool::Face { body: sheet, face };
    let split = match face_meet(x, &tool, false) {
        Ok(FaceMeet::Split(split)) => split,
        Ok(FaceMeet::Ends | FaceMeet::Short) => return Ok(None),
        Err(e) if halted(&e) => return Err(e),
        Err(_) => return Ok(None),
    };
    let faces: Vec<usize> = met.iter().map(|(k, _)| *k).collect();
    if cut_regions(x, &split, &tool)?.1 < 2 || !crosses_where_met(x, &split, &tool, sheet, &faces)? {
        return Ok(None);
    }
    keep_cut(x, &split, &tool, TrimKeep::Regions(keep.points())).map(Some)
}

/// Whether `tool` (the surface of one of the faces `faces` of `sheet`) crosses `x` along every line
/// it cut it along (`split`; edges that share a vertex are one line), a piece on either side of the
/// tool at each edge, and those faces come to each of the lines. A boundary edge of `x` that lies on
/// the tool is no such line: nothing is cut there.
fn crosses_where_met(x: &Body, split: &Body, tool: &SplitTool, sheet: &Body, faces: &[usize]) -> Result<bool> {
    let touch = touch_of(x);
    let sides = face_sides(split, &ToolSide::of(tool, x)?)?;
    let on_cut = on_the_cut(x, split, tool)?;
    let mut lines: Vec<(Vec<usize>, Vec<u32>)> = Vec::new();
    for (k, e) in split.record().edges.iter().enumerate().filter(|(k, e)| on_cut.get(*k) == Some(&true) && e.uses.len() > 1) {
        let beside = |beyond: fn(f64, f64) -> bool| e.uses.iter().any(|u| sides.get(u.face as usize).is_some_and(|s| beyond(*s, touch)));
        if !(beside(|s, t| s > t) && beside(|s, t| s < -t)) {
            return Ok(false);
        }
        let (mut edges, mut ends) = (vec![k], e.vertices.to_vec());
        lines.retain(|(line, at)| {
            let joined = at.iter().any(|v| ends.contains(v));
            if joined {
                edges.extend(line);
                ends.extend(at);
            }
            !joined
        });
        lines.push((edges, ends));
    }
    for (line, _) in &lines {
        let reach = crate::distance::edges_closest(split, line, sheet, crate::distance::Members::Faces(faces))?.ok_or_else(unmeasured)?;
        if reach.distance > touch {
            return Ok(false);
        }
    }
    Ok(!lines.is_empty())
}

/// Whether face `face` of `sheet`, which touches `x` (at `on_x`, its exact closest point on `x`),
/// touches it off the boundary edges of `x` (`rim`): inside a face of `x`, or on a join of its
/// faces. Asked at the points where such a touch shows: `on_x`; where each edge of the face
/// (a side of the sheet, or a join of its faces) touches `x`; and the middle of each edge two
/// faces of `x` share once `x` is split by the face's surface, extended (the cut that face makes
/// in `x` where it reaches across, and the joins of `x`). A sheet that only ends on `x`'s edges
/// (a wall round an inside corner of a floor, standing on its edges) touches it at none of them;
/// one that stands on `x`, or crosses it without parting it, touches it at one. Each answer is
/// by the exact closest points.
fn touches_inside(x: &Body, rim: &Boundary, sheet: &Body, face: usize, on_x: Vec3) -> Result<bool> {
    let touch = touch_of(x);
    if rim.ids.is_empty() {
        return Ok(true);
    }
    let off_rim = |p: Vec3| -> Result<bool> {
        Ok(crate::distance::point_closest(p, x, crate::distance::Members::Edges(&rim.ids))?.ok_or_else(unmeasured)?.distance > touch)
    };
    if off_rim(on_x)? {
        return Ok(true);
    }
    let own: Vec<usize> = (0..x.face_count()).collect();
    let sides: Vec<usize> =
        sheet.record().edges.iter().enumerate().filter(|(_, e)| e.uses.iter().any(|u| u.face as usize == face)).map(|(k, _)| k).collect();
    for edge in sides {
        let c = crate::distance::edges_closest(sheet, &[edge], x, crate::distance::Members::Faces(&own))?.ok_or_else(unmeasured)?;
        if c.distance <= touch && off_rim(c.to)? {
            return Ok(true);
        }
    }
    let all: Vec<usize> = (0..x.face_count()).collect();
    let split = match crate::splitface::split_if_crossed_as_it_is(x, &all, &SplitTool::Face { body: sheet, face }) {
        Ok(Some((split, _))) => split,
        Ok(None) | Err(KernelError::Invalid(_)) => x.clone(),
        Err(e) => return Err(e),
    };
    for mid in boundary(&split)?.seams {
        let d = crate::distance::point_closest(mid, sheet, crate::distance::Members::Faces(&[face]))?.ok_or_else(unmeasured)?.distance;
        if d <= touch {
            return Ok(true);
        }
    }
    Ok(false)
}

/// How a surface meets the surface of a face, extended ([`face_meet`]).
enum FaceMeet {
    /// Split where the face's surface crosses it.
    Split(Box<Body>),
    /// It ends on the face's surface.
    Ends,
    /// It stops short of it.
    Short,
}

/// How `x` meets `tool`, the surface of a face, extended: split where the exact split of every
/// face of `x` cuts one, or where a join of its faces lies on the tool (its middle within
/// [`touch_of`]) and the faces that share it lie on both sides of the tool (it runs along that
/// join: `x` as it is, each face its own; a fold whose faces stay on one side parts nothing,
/// whatever other faces lie beyond); ending on it where the middle or an end (a corner) of a
/// boundary edge of `x` lies on it; else short of it. A tool that stops inside `x` is refused ([`crate::splitface::split_if_crossed`]);
/// where only how they meet is asked (`probe`), it parts nothing.
fn face_meet(x: &Body, tool: &SplitTool, probe: bool) -> Result<FaceMeet> {
    let all: Vec<usize> = (0..x.face_count()).collect();
    // A probe asks of the face as it stands: the path it serves cuts by the sheet as it is, or
    // as Surface Extend grows it, never by one face continued.
    let split = if probe { crate::splitface::split_if_crossed_as_it_is(x, &all, tool) } else { crate::splitface::split_if_crossed(x, &all, tool) };
    let split = match split {
        Err(KernelError::Invalid(_)) if probe => None,
        split => split?,
    };
    if let Some((split, _)) = split
        && split.face_count() > x.face_count()
    {
        return Ok(FaceMeet::Split(Box::new(split)));
    }
    let side = if probe { ToolSide::of_as_it_is(tool, x)? } else { ToolSide::of(tool, x)? };
    let touch = touch_of(x);
    let rim = boundary(x)?;
    let sides = face_sides(x, &side)?;
    let on = |faces: &[usize], beyond: fn(f64, f64) -> bool| faces.iter().any(|f| sides.get(*f).is_some_and(|s| beyond(*s, touch)));
    let parted =
        rim.seams.iter().zip(&rim.seam_faces).any(|(m, faces)| side.at(*m).abs() <= touch && on(faces, |s, t| s > t) && on(faces, |s, t| s < -t));
    if parted {
        return Ok(FaceMeet::Split(Box::new(whole(x))));
    }
    let (gap, _) = nearest_of(&rim.edges, |p| Ok(side.at(p).abs()))?;
    let corner = rim.ends.iter().any(|p| side.at(*p).abs() <= touch);
    Ok(if gap <= touch || corner { FaceMeet::Ends } else { FaceMeet::Short })
}

/// `x` (the `name` surface) extended to meet `other` where it stops short of it (`m`), `None`
/// where it does not: naturally, its side nearest the other ([`nearest_boundary_run`]), up to the
/// surface (extended) of `other` where it lies on one surface (`one`), or else up to `sheet`
/// (`other`, extended itself where it stopped short) as it is. Nearest is by the edges' middles:
/// their exact offset from the surface, or their exact distance from the sheet's faces. Where the
/// faces of `x` lie on several surfaces its other ends are extended too, unless `sides` is the
/// nearest alone, and `told` what came of them ([`every_end`]); one on a single surface is grown on
/// once the other is cut ([`every_short_side`]). A side that would only pass beside `sheet`, meeting
/// none of its faces, does not reach it ([`Target::extended`]). A refused extension says which
/// surface it was.
fn reach(
    x: &Body,
    m: &Meet,
    other: &Body,
    one: bool,
    sheet: &Body,
    sides: ShortSides,
    name: &'static str,
    told: &mut Vec<FurtherSide>,
) -> Result<Option<Grown>> {
    if !matches!(m, Meet::Short) {
        return Ok(None);
    }
    let named = |e: KernelError| match e {
        KernelError::Invalid(why) => KernelError::Invalid(format!("the {name} surface can't be extended to meet the other one: {why}")),
        e => e,
    };
    let tool = SplitTool::Face { body: other, face: 0 };
    let target = Target { one, tool: &tool, sheet };
    let gap = target.gap(x)?;
    let at = nearest_boundary_run(x, |p| gap.at(p))?;
    let nearest = target.extended(x, &at);
    if sides == ShortSides::Nearest || on_one_surface(x) {
        return nearest.map(|body| Some(Grown { body, at })).map_err(named);
    }
    every_end(x, nearest, at, &target, &gap, name, told).map(Some).map_err(named)
}

/// `x` (the `name` surface), short of the other, whose faces lie on several surfaces, extended up
/// to `target` at its side nearest it (`nearest`, at the edges with middles `at`, or why it can't
/// be) and at every other end of it (#37815). Such a surface cuts the other only where it reaches,
/// so an end left short leaves no line in the other to find it by, as [`every_short_side`] finds
/// the sides of a surface that cuts with all of itself. Instead each other side ([`other_sides`],
/// nearest first) that shares no corner with one already extended is extended with those where it
/// heads toward the target ([`heads_toward`]) and comes down on the other itself ([`lands_on`]).
///
/// `told` is given each side extended, and each that heads toward the target and is left as it was,
/// with why. A failure at one of them is such a reason too, also one inside the kernel, since the
/// other sides are extended without it; only a stop is passed on. Where no side can be extended, the
/// nearest one's refusal stands.
fn every_end(
    x: &Body,
    nearest: Result<Body>,
    at: Vec<Vec3>,
    target: &Target,
    gap: &Gap,
    name: &'static str,
    told: &mut Vec<FurtherSide>,
) -> Result<Grown> {
    let (rim, record) = (boundary(x)?, crate::native::shared_brep_record(x)?);
    let others = other_sides(&rim, &at, gap)?;
    let first = at.first().copied();
    let (mut grown, refused) = match nearest {
        Ok(body) => (Some(Grown { body, at }), None),
        Err(e) if halted(&e) => return Err(e),
        Err(e) => (None, Some(e)),
    };
    let nearest_let_go = refused.is_some();
    let mut tell = |at: Option<Vec3>, left_short: Option<String>| {
        told.push(FurtherSide { surface: name, at, left_short, nearest_let_go, there: OtherThere::Uncut });
    };
    if let Some(e) = &refused {
        tell(first, Some(format!("it can't be continued to the other: {}", said(e))));
    }
    for side in others {
        let at = side.first().and_then(|k| rim.edges.get(*k)).map(|(mid, _)| *mid);
        match end_grown(x, &rim, &record, &side, grown.as_ref(), target, gap) {
            Ok(None) => {}
            Ok(Some(further)) => {
                tell(at, None);
                grown = Some(further);
            }
            Err(e) if work_stopped(&e) => return Err(e),
            Err(e) => tell(at, Some(said(&e))),
        }
    }
    match (grown, refused) {
        (Some(grown), _) => Ok(grown),
        (None, Some(e)) => Err(e),
        (None, None) => Err(KernelError::Internal("trim: no side was extended".into())),
    }
}

/// `x` extended at its side `side` (edges of its boundary `rim`) too, with those `grown` was
/// extended at, for [`every_end`]; `None` where that side shares a corner with one of those or
/// doesn't head toward the target. Refused where it can't be extended, or would come down beside
/// the other.
fn end_grown(
    x: &Body,
    rim: &Boundary,
    record: &solidcore_record::brep::Brep,
    side: &[usize],
    grown: Option<&Grown>,
    target: &Target,
    gap: &Gap,
) -> Result<Option<Grown>> {
    let edges = || side.iter().filter_map(move |k| Some((rim.edges.get(*k)?, *rim.edge_ids.get(*k)?)));
    let mut at = grown.map(|g| g.at.clone()).unwrap_or_default();
    let taken =
        rim.edges.iter().filter(|(mid, _)| at.contains(mid)).any(|(_, ends)| edges().any(|((_, own), _)| own.iter().any(|v| ends.contains(v))));
    if taken {
        return Ok(None);
    }
    let mut heads = false;
    for ((mid, _), edge) in edges() {
        heads = heads || heads_toward(x, record, edge, *mid, gap)?;
    }
    if !heads {
        return Ok(None);
    }
    at.extend(edges().map(|((mid, _), _)| *mid));
    // Extended alone, it is of use only where it comes down on the other itself ([`lands_on`]).
    let body = match grown {
        None if target.one => crate::surface_extend::extend_surface_onto(x, &at, &natural(target.limit()), target.sheet),
        _ => target.extended(x, &at),
    };
    let body = body.map_err(|e| match e {
        KernelError::Invalid(why) => KernelError::Invalid(format!("it can't be continued to the other: {why}")),
        e => e,
    })?;
    if !lands_on(&body, grown.map_or(x, |g| &g.body), target, gap)? {
        return Err(KernelError::Invalid("extended there, it would meet the other's surface only past the end of the other".into()));
    }
    Ok(Some(Grown { body, at }))
}

/// Whether the side by which `extended` runs on past `before`, up to the surface of `target`, ends
/// on the other itself: one of the boundary edges `extended` has on that surface, and `before` has
/// not, touches its sheet. A flat side can meet the surface far past the end of the sheet, where it
/// would cut nothing. One extended up to a sheet as it is ends on it always.
fn lands_on(extended: &Body, before: &Body, target: &Target, gap: &Gap) -> Result<bool> {
    if !target.one {
        return Ok(true);
    }
    let touch = touch_of(extended);
    let (now, was) = (boundary(extended)?, boundary(before)?);
    let mut ends = Vec::new();
    for ((mid, _), edge) in now.edges.iter().zip(&now.edge_ids) {
        if gap.at(*mid)? <= touch && !was.edges.iter().any(|(m, _)| (*m - *mid).len() <= touch) {
            ends.push(*edge);
        }
    }
    Ok(!ends.is_empty() && edges_touch(extended, &ends, target.sheet, touch)?)
}

/// Whether one of the edges `edges` of `x` lies on or ends at the faces of `other`, within `touch`.
fn edges_touch(x: &Body, edges: &[usize], other: &Body, touch: f64) -> Result<bool> {
    let faces: Vec<usize> = (0..other.face_count()).collect();
    let reach = crate::distance::edges_closest(x, edges, other, crate::distance::Members::Faces(&faces))?.ok_or_else(unmeasured)?;
    Ok(reach.distance <= touch)
}

/// A surface extended where it stopped short of the other ([`reach`], [`grown`]), and the
/// middles of the boundary edges it was extended at.
pub(crate) struct Grown {
    pub(crate) body: Body,
    pub(crate) at: Vec<Vec3>,
}

/// What a surface short of the other grows up to: the surface (extended) of `tool`, the other's
/// first face, where the other lies on one surface (`one`); else `sheet` (the other, or the other
/// as grown itself) as it is.
struct Target<'a> {
    one: bool,
    tool: &'a SplitTool<'a>,
    sheet: &'a Body,
}

impl<'a> Target<'a> {
    /// How far a point is from the target, as seen from surface `x`: its exact offset from the
    /// tool's surface, or its exact distance from the sheet's faces.
    fn gap(&self, x: &Body) -> Result<Gap<'a>> {
        Ok(if self.one { Gap::Surface(ToolSide::of(self.tool, x)?) } else { Gap::Sheet(self.sheet, (0..self.sheet.face_count()).collect()) })
    }

    /// An extension's limit at the target.
    fn limit(&self) -> ExtendLimit<'a> {
        if self.one { ExtendLimit::UpTo(self.tool) } else { ExtendLimit::UpToBody(self.sheet) }
    }

    /// `x` extended naturally at its boundary edges with middles `at`, up to the target. An extension
    /// that would only pass beside the sheet is refused, though Surface Extend takes it there: it has
    /// nothing there to be trimmed by ([`crate::surface_extend::extend_onto_body`]).
    fn extended(&self, x: &Body, at: &[Vec3]) -> Result<Body> {
        crate::surface_extend::extend_onto_body(x, at, &natural(self.limit()))
    }
}

/// How far a point is from a [`Target`].
enum Gap<'a> {
    Surface(ToolSide),
    Sheet(&'a Body, Vec<usize>),
}

impl Gap<'_> {
    fn at(&self, p: Vec3) -> Result<f64> {
        match self {
            Gap::Surface(side) => Ok(side.at(p).abs()),
            Gap::Sheet(sheet, faces) => {
                Ok(crate::distance::point_closest(p, sheet, crate::distance::Members::Faces(faces))?.ok_or_else(unmeasured)?.distance)
            }
        }
    }
}

/// Surface `x` extended up to the one-face sheet `face`, as [`mutual_trim`] first extends it (at
/// its side nearest it), where it stops short of that face's surface; `None` where it meets it as
/// it is. Its other short sides are grown once the faces its seam runs across are known, which
/// is what this tells ([`crate::faces_crossed_from`], [`grown_on_for`]).
pub(crate) fn extended_to_face(x: &Body, face: &Body) -> Result<Option<Grown>> {
    let m = match face_meet(x, &SplitTool::Face { body: face, face: 0 }, false)? {
        FaceMeet::Short => Meet::Short,
        FaceMeet::Split(_) | FaceMeet::Ends => return Ok(None),
    };
    reach(x, &m, face, true, face, ShortSides::Nearest, "first", &mut Vec::new())
}

/// Surface `x`, `grown` up to the one-face sheet `face` ([`extended_to_face`]), grown on at every
/// other side that a mutual trim with `other` (faces of a solid, `face` among them), kept at
/// `keep`, would grow it at ([`every_short_side`]): those facing a line `other` is cut along that
/// `grown` doesn't reach; with the middle of the first of them. The sides `grown` grew at stay
/// grown, also one that meets none of `other`: it may come down on a face of the solid not taken
/// yet. Only where they can't all be grown together, `grown` meets none of `other` and it `may_let_go`
/// are the others grown without it, as the mutual trim grows them. `None` where there is no such
/// side, and where `other` isn't cut by it, or a side can't be continued.
pub(crate) fn grown_on_for(x: &Body, grown: &Grown, face: &Body, other: &Body, keep: Vec3, may_let_go: bool) -> Result<Option<(Grown, Vec3)>> {
    let read = || -> Result<Option<(Grown, Vec3)>> {
        let Meet::Cut(cut) = meet(other, &grown.body, on_one_surface(&grown.body), TrimKeep::Side(keep), "second")? else { return Ok(None) };
        let tool = SplitTool::Face { body: face, face: 0 };
        let target = Target { one: true, tool: &tool, sheet: face };
        let Some(found) = other_short_sides(x, grown, &target, other, &cut)? else { return Ok(None) };
        let first = found.first;
        let at = found.at_with(grown);
        match target.extended(x, &at) {
            Ok(body) => Ok(Some((Grown { body, at }, first))),
            Err(e) if halted(&e) || !may_let_go || found.nearest_meets => Err(e),
            Err(_) => {
                let body = target.extended(x, &found.at)?;
                Ok(Some((Grown { body, at: found.at }, first)))
            }
        }
    };
    match read() {
        Err(e) if !halted(&e) => Ok(None),
        grown => grown,
    }
}

/// A natural extension of the edges picked, with their neighbours, up to `limit`.
fn natural(limit: ExtendLimit<'_>) -> ExtendOptions<'_> {
    ExtendOptions { mode: ExtendMode::Natural, limit, neighbours: true, angle: 0.0, face: None }
}

/// How far out across a boundary edge, in sizes of its surface, [`heads_toward`] steps to see
/// whether the surface continued comes nearer its target: far enough that the gap's change
/// (a thousandth of the size times the slope) stands clear of the gaps' accuracy ([`touch_of`],
/// a millionth of the size) at any slope over a thousandth, near enough that a curved surface's
/// continuation is still the edge's tangent plane to a millionth of the size at any radius over
/// half the size.
const STEP: f64 = 1e-3;

/// `x` (the `name` surface), short of the other, grown at its side nearest it to `grown`, and
/// `cut`, what the other (`other`) keeps cut by it, made whole: grown on at every other side of
/// `x` the other is cut along (#36215). The other is cut wherever the surface of `x`, extended,
/// crosses it, and each such line needs an edge of `x` on it; growing only the side nearest
/// leaves an arch whose two ends both stop short of a floor joined to the floor under one end,
/// the floor cut under both. So each line of `cut` that `grown` does not reach
/// ([`unmet_cuts`]) is matched to the side of `x` nearest it of those that head toward the
/// target, other than the side grown already ([`short_side_facing`]: that one, grown, reaches
/// its own line, so a line it misses is another side's, however near), and `x` is grown again, at the first side and all those
/// together in one extension, up to `target`. The first side is let go where, grown, it meets the
/// other nowhere: nearest the target's surface, it can come down beside the other, which ends
/// before it. Not for a farther side at a corner of its own ([`beside_corner`]). The other is then
/// cut again by `x` as grown (`recut`) where its cut was by the grown surface itself; else (its cut by the surface of `x`
/// extended, or by `x` as grown, which growing it elsewhere doesn't move) it stands. Each side
/// grown on has to bring `x` to one more line of that cut. One that doesn't is no answer to the
/// line it was grown for: where a curved other was cut twice by the same end of `x`, extended
/// through it, the second line is gone once `x` ends at the first, and a side beside that end only
/// runs on along the other's surface, however far off the other that is.
///
/// A line no other side of `x` heads toward is a cut wider than `x`, left as it is (a wall
/// narrower than its floor, or a quarter arch whose top end runs level). Main's
/// result stands, unchanged, whenever every line is met or no other side is found. Where a side
/// is found but `x` can't be grown there too (the extension refused, or grown it still misses its
/// line, or comes to no line of its own: [`still_short`]), or the lines and sides can't be
/// measured, or the result cut again or checked, main's result stands as well, grown at its one
/// side: a valid sheet, only incomplete, and a design that built on main (a Surface Fillet or
/// Chamfer reaching here too) still builds. That is never silent: the [`FurtherSide`] returned with
/// it names the side not grown, where one was found, and why. With [`ShortSides::Nearest`] no other
/// side is looked for. Only a stop or a kernel failure inside ([`halted`]) is passed on.
fn every_short_side(
    x: &Body,
    grown: &Grown,
    target: &Target,
    other: &Body,
    cut: Body,
    recut: Option<&dyn Fn(&Body) -> Result<Body>>,
    sides: ShortSides,
    name: &'static str,
) -> Result<(Body, Body, Option<FurtherSide>)> {
    if sides == ShortSides::Nearest {
        return Ok((grown.body.clone(), cut, None));
    }
    let main = |cut: Body, at: Option<Vec3>, why: String| {
        Ok((grown.body.clone(), cut, Some(FurtherSide { surface: name, at, left_short: Some(why), nearest_let_go: false, there: OtherThere::Cut })))
    };
    let found = match other_short_sides(x, grown, target, other, &cut) {
        Ok(Some(found)) => found,
        Ok(None) => return Ok((grown.body.clone(), cut, None)),
        Err(e) if halted(&e) => return Err(e),
        Err(e) => return main(cut, None, format!("its other sides can't be measured against the other's cut lines: {e}")),
    };
    let (first, nearest_meets) = (found.first, found.nearest_meets);
    let at = if nearest_meets { found.at_with(grown) } else { found.at.clone() };
    let regrown = match target.extended(x, &at) {
        Ok(regrown) => regrown,
        Err(e) if halted(&e) => return Err(e),
        Err(e) => return main(cut, Some(first), format!("it can't be continued to the other: {}", said(&e))),
    };
    let recut = match recut {
        None => Ok(cut.clone()),
        Some(recut) => recut(&regrown),
    };
    let checked = recut.and_then(|again| {
        let missed = still_short(x, &found, grown, &regrown, other, &again)?;
        Ok((missed.map(|(side, why)| (side, why.to_string())), again))
    });
    match checked {
        Ok((None, again)) => {
            let told = FurtherSide { surface: name, at: Some(first), left_short: None, nearest_let_go: !nearest_meets, there: OtherThere::Cut };
            Ok((regrown, again, Some(told)))
        }
        Ok((Some((side, why)), _)) => main(cut, Some(side), why),
        Err(e) if halted(&e) => Err(e),
        Err(e) => main(cut, Some(first), format!("grown there too, the result can't be cut again or checked: {}", said(&e))),
    }
}

/// A failure as a note says it: a refusal's reason alone, anything else as the kernel says it.
fn said(e: &KernelError) -> String {
    match e {
        KernelError::Invalid(why) => why.clone(),
        e => e.to_string(),
    }
}

/// The sides of a surface to grow on, besides those it was grown at first ([`other_short_sides`]).
struct OtherSides<'a> {
    /// The surface's boundary and record, and the gap to the target.
    rim: Boundary,
    record: std::sync::Arc<solidcore_record::brep::Brep>,
    gap: Gap<'a>,
    /// The middles of the edges to grow at, the first side's first.
    at: Vec<Vec3>,
    /// The middle of the first side found.
    first: Vec3,
    /// How many sides those are: runs of edges, each facing a line of its own.
    count: usize,
    /// How many lines the other is cut along the surface as first grown reaches.
    reached: usize,
    /// Whether the surface as first grown meets the other anywhere.
    nearest_meets: bool,
    /// The middles of the edges that face no line: those grown at first, and of [`beside_corner`].
    passed: Vec<Vec3>,
}

impl OtherSides<'_> {
    /// The edges to grow at with those `grown` grew at, those first.
    fn at_with(&self, grown: &Grown) -> Vec<Vec3> {
        grown.at.iter().chain(&self.at).copied().collect()
    }
}

/// The sides of `x` to grow on, besides those `grown` grew at ([`every_short_side`]): `None`
/// where `grown` reaches every line it cuts `cut` along, or no other side of `x` heads toward a
/// line it misses.
fn other_short_sides<'a>(x: &Body, grown: &Grown, target: &Target<'a>, other: &Body, cut: &Body) -> Result<Option<OtherSides<'a>>> {
    let (lines, reached) = unmet_cuts(&grown.body, other, cut)?;
    if lines.is_empty() {
        return Ok(None);
    }
    let rim = boundary(x)?;
    let record = crate::native::shared_brep_record(x)?;
    let gap = target.gap(x)?;
    let nearest_meets = reached > 0 || ends_on(&grown.body, other)?;
    let mut passed = grown.at.clone();
    if !nearest_meets {
        passed.extend(beside_corner(&rim, &gap, &grown.at, touch_of(x))?);
    }
    let mut at = Vec::new();
    let (mut first, mut count) = (None, 0);
    for line in &lines {
        let Some(run) = short_side_facing(x, &rim, &record, &gap, cut, line, &passed)? else { continue };
        if run.iter().any(|p| passed.contains(p)) {
            continue;
        }
        first = first.or(run.first().copied());
        let known = at.len();
        for p in run {
            if !at.contains(&p) {
                at.push(p);
            }
        }
        count += usize::from(at.len() > known);
    }
    Ok(first.map(|first| OtherSides { rim, record, gap, at, first, count, reached, nearest_meets, passed }))
}

/// The sides of a surface (its boundary `rim`) that share a corner with the one with the edge
/// middles `at` and lie farther from the target than it by `gap`, by more than `touch`: the
/// middles of their edges. Where the side at `at` is grown and comes down beside the other sheet,
/// such a side is no better answer: of two sides at a corner the nearer one is the one that faces
/// the target. The farther one runs on along the target's surface from that same corner, and meets
/// the other near its tip, if at all. One as near as the side at `at` faces the target as
/// much, so it may meet the other instead (a square standing on its corner, one side over a floor).
fn beside_corner(rim: &Boundary, gap: &Gap, at: &[Vec3], touch: f64) -> Result<Vec<Vec3>> {
    let mut near = f64::INFINITY;
    for p in at {
        near = near.min(gap.at(*p)?);
    }
    let corners: Vec<u32> = rim.edges.iter().filter(|(mid, _)| at.contains(mid)).flat_map(|(_, ends)| *ends).collect();
    let mut farther = Vec::new();
    for side in other_sides(rim, at, gap)? {
        let edges: Vec<&(Vec3, [u32; 2])> = side.iter().filter_map(|k| rim.edges.get(*k)).collect();
        if !edges.iter().any(|(_, ends)| ends.iter().any(|v| corners.contains(v))) {
            continue;
        }
        let mut least = f64::INFINITY;
        for (mid, _) in &edges {
            least = least.min(gap.at(*mid)?);
        }
        if least > near + touch {
            farther.extend(edges.iter().map(|(mid, _)| *mid));
        }
    }
    Ok(farther)
}

/// Why `regrown` (`x` grown at every side found, [`every_short_side`]) is no answer to `cut`, with
/// the middle of the side that is short; `None` where it is one:
/// - a line it still misses, whose side of `x` heads toward the target, wasn't the side `grown`
///   grew at first, and came down on no other line that `grown` misses. A line can be in several
///   pieces (the other has a hole or a slot across it), and the side that came down on one of them
///   is as wide as it is: a piece beside it is left as a cut wider than `x` is;
/// - `regrown` doesn't reach as many lines more than `grown` did as sides were found: the first of
///   these is told.
fn still_short(x: &Body, found: &OtherSides, grown: &Grown, regrown: &Body, other: &Body, cut: &Body) -> Result<Option<(Vec3, &'static str)>> {
    let facing = |line: &[usize]| -> Result<Option<Vec<Vec3>>> {
        let run = short_side_facing(x, &found.rim, &found.record, &found.gap, cut, line, &found.passed)?;
        Ok(run.filter(|run| !run.iter().any(|p| found.passed.contains(p))))
    };
    let (unmet, reached) = unmet_cuts(regrown, other, cut)?;
    let mut came_down: Vec<Vec3> = Vec::new();
    if !unmet.is_empty() {
        for line in unmet_cuts(&grown.body, other, cut)?.0 {
            if !unmet.contains(&line) {
                came_down.extend(facing(&line)?.into_iter().flatten());
            }
        }
    }
    for line in &unmet {
        if let Some(run) = facing(line)?
            && !run.iter().any(|p| came_down.contains(p))
        {
            return Ok(run.first().map(|side| (*side, "extended, it still doesn't reach the line the other is cut along there")));
        }
    }
    Ok((reached < found.reached + found.count).then_some((found.first, "extended there, it comes to no line the other is cut along")))
}

/// Whether failure `e` is the work's own, to be passed on rather than read as an answer: the
/// work was cancelled or its allowance spent ([`crate::surface_extend::stopped`]), or the kernel
/// failed inside ([`KernelError::Internal`]: a defect, never a result to fall back from).
pub(crate) fn halted(e: &KernelError) -> bool {
    matches!(e, KernelError::Internal(_)) || work_stopped(e)
}

/// Whether failure `e` is that the work was stopped: cancelled, or its allowance spent.
fn work_stopped(e: &KernelError) -> bool {
    matches!(e, KernelError::Stopped(_)) || crate::surface_extend::stopped()
}

/// The exact distance from `p` to the members `to` of `body`.
fn distance_to(p: Vec3, body: &Body, to: crate::distance::Members) -> Result<f64> {
    Ok(crate::distance::point_closest(p, body, to)?.ok_or_else(unmeasured)?.distance)
}

/// The lines `cut` (what the other surface, `other`, keeps once cut) was cut along that `grown`
/// does not reach. A line is the free edges of `cut` that lie inside `other`: their middles on
/// its faces and off its boundary edges (the cut's edges, not its own sides), within
/// [`touch_of`]; edges that share a vertex are one line (a cut across a join of its faces). It
/// is reached where any point of it lies within [`touch_of`] of the faces of `grown`, so a line
/// `grown` meets over part of its length (a wall narrower than its floor) is reached. Each line
/// by the indices of its edges in `cut`; and how many lines are reached.
fn unmet_cuts(grown: &Body, other: &Body, cut: &Body) -> Result<(Vec<Vec<usize>>, usize)> {
    use crate::distance::Members;
    let touch = touch_of(other).max(touch_of(grown));
    let sides = boundary(other)?.ids;
    let inside: Vec<usize> = (0..other.face_count()).collect();
    let record = crate::native::shared_brep_record(cut)?;
    let mut lines: Vec<(Vec<usize>, Vec<u32>)> = Vec::new();
    for (k, e) in record.edges.iter().enumerate() {
        if e.uses.len() != 1 {
            continue;
        }
        let Ok(curve) = ExactCurve::read(e.parameters()) else { continue };
        let Some(mid) = curve.point(0.5 * (e.interval[0] + e.interval[1])) else { continue };
        if distance_to(mid, other, Members::Faces(&inside))? > touch
            || (!sides.is_empty() && distance_to(mid, other, Members::Edges(&sides))? <= touch)
        {
            continue;
        }
        let (mut edges, mut ends) = (vec![k], e.vertices.to_vec());
        lines.retain(|(line, at)| {
            let joined = at.iter().any(|v| ends.contains(v));
            if joined {
                edges.extend(line);
                ends.extend(at);
            }
            !joined
        });
        lines.push((edges, ends));
    }
    let faces: Vec<usize> = (0..grown.face_count()).collect();
    let (mut unmet, mut reached) = (Vec::new(), 0);
    for (line, _) in lines {
        let reach = crate::distance::edges_closest(cut, &line, grown, Members::Faces(&faces))?.ok_or_else(unmeasured)?;
        if reach.distance > touch {
            unmet.push(line);
        } else {
            reached += 1;
        }
    }
    Ok((unmet, reached))
}

/// Free edges of `cut` created by cutting `other`: their middles lie on `other`'s faces and off
/// `other`'s own boundary edges, within `touch`.
fn cut_edges_of(other: &Body, cut: &Body, touch: f64) -> Result<Vec<usize>> {
    use crate::distance::Members;
    let sides = boundary(other)?.ids;
    let inside: Vec<usize> = (0..other.face_count()).collect();
    let record = crate::native::shared_brep_record(cut)?;
    let mut edges = Vec::new();
    for (k, e) in record.edges.iter().enumerate() {
        if e.uses.len() != 1 {
            continue;
        }
        let Ok(curve) = ExactCurve::read(e.parameters()) else { continue };
        let Some(mid) = curve.point(0.5 * (e.interval[0] + e.interval[1])) else { continue };
        if distance_to(mid, other, Members::Faces(&inside))? > touch
            || (!sides.is_empty() && distance_to(mid, other, Members::Edges(&sides))? <= touch)
        {
            continue;
        }
        edges.push(k);
    }
    Ok(edges)
}

/// Original boundary edges of `x` that leave an open slot against `other`'s cut line even though
/// `x` already crosses `other` at another part of that same cut line (solidcraft#44302).
struct CrossingShortSides {
    /// Midpoints of the original boundary edges of `x` to extend.
    at: Vec<Vec3>,
    /// Midpoint of the first short boundary edge on the trimmed sheet (for notes).
    first: Vec3,
    /// Maximum distance from sampled unmet points on `other`'s cut edges to the trimmed sheet.
    max_gap: f64,
}

/// Finds boundary edges of `trimmed_x` (already cut by `other`) that meet `cut`'s cut edges at an
/// endpoint, lie off `other` along their interior, head toward both `target` and `cut`'s cut
/// edges, and face an uncovered stretch of `cut`'s cut edges (solidcraft#44302). Maps each back to
/// the original boundary edge of `x`.
fn crossing_short_sides(x: &Body, trimmed_x: &Body, target: &Target, other: &Body, cut: &Body) -> Result<Option<CrossingShortSides>> {
    use crate::distance::Members;
    let touch = touch_of(other).max(touch_of(trimmed_x));
    let cut_edges = cut_edges_of(other, cut, touch)?;
    if cut_edges.is_empty() {
        return Ok(None);
    }
    let cut_rec = crate::native::shared_brep_record(cut)?;
    let trimmed_faces: Vec<usize> = (0..trimmed_x.face_count()).collect();
    let mut max_gap = 0.0_f64;
    for &k in &cut_edges {
        let Some(e) = cut_rec.edges.get(k) else { continue };
        let Ok(curve) = ExactCurve::read(e.parameters()) else { continue };
        let (t0, t1) = (e.interval[0], e.interval[1]);
        for i in 1..=9 {
            let t = t0 + (t1 - t0) * (f64::from(i) / 10.0);
            let Some(pt) = curve.point(t) else { continue };
            let d = distance_to(pt, trimmed_x, Members::Faces(&trimmed_faces))?;
            if d.is_finite() && d > max_gap {
                max_gap = d;
            }
        }
    }
    if max_gap <= touch {
        return Ok(None);
    }

    let trimmed_rim = boundary(trimmed_x)?;
    let trimmed_rec = crate::native::shared_brep_record(trimmed_x)?;
    let gap = target.gap(trimmed_x)?;
    let orig_rim = boundary(x)?;

    let mut at: Vec<Vec3> = Vec::new();
    let mut first: Option<Vec3> = None;
    for (k, ((mid, _), &edge_id)) in trimmed_rim.edges.iter().zip(&trimmed_rim.edge_ids).enumerate() {
        if gap.at(*mid)? <= touch {
            continue;
        }
        // Only close an uncovered slot bounded on BOTH sides by the cut line: collect this edge's
        // coplanar boundary run across face joins and require both outer endpoints of that run to
        // lie on `cut_edges`. That rejects free sides and slanted sides of a narrow wall whose
        // far end sits off the other surface.
        let run = run_edges(&trimmed_rim, k);
        let mut counts: std::collections::BTreeMap<u32, usize> = std::collections::BTreeMap::new();
        for &rk in &run {
            if let Some((_, ends)) = trimmed_rim.edges.get(rk) {
                for &vid in ends {
                    *counts.entry(vid).or_insert(0) += 1;
                }
            }
        }
        let outer_ends: Vec<u32> = counts.into_iter().filter(|&(_, c)| c == 1).map(|(v, _)| v).collect();
        if outer_ends.len() != 2 {
            continue;
        }
        let mut both_on_cut = true;
        for &vid in &outer_ends {
            let Some(v) = trimmed_rec.vertices.get(vid as usize) else {
                both_on_cut = false;
                break;
            };
            let pt = Vec3::new(v.point[0], v.point[1], v.point[2]);
            if distance_to(pt, cut, Members::Edges(&cut_edges))? > touch {
                both_on_cut = false;
                break;
            }
        }
        if !both_on_cut {
            continue;
        }
        // Must head toward the target surface AND toward the actual cut edges on `cut` (rejecting
        // edges parallel to the other surface such as a narrow wall's side, and edges facing away
        // from a partial curved wall such as a half-cylinder's open diameter).
        if !heads_toward(trimmed_x, &trimmed_rec, edge_id, *mid, &gap)? {
            continue;
        }
        let Some(e) = trimmed_rec.edges.get(edge_id) else { continue };
        let Some(face) = e.uses.first().filter(|u| u.r#loop == 0).map(|u| u.face as usize) else { continue };
        let inward = match trimmed_x.edge_inward(edge_id, face) {
            Ok(v) => Vec3::from(v),
            Err(KernelError::Invalid(_) | KernelError::Failed(_)) => continue,
            Err(err) => return Err(err),
        };
        let Some(closest_cut) = crate::distance::point_closest(*mid, cut, Members::Edges(&cut_edges))? else { continue };
        let here_cut = closest_cut.distance;
        if here_cut <= touch {
            continue;
        }
        let step = (trimmed_x.size() * STEP).min(0.5 * here_cut);
        let next_cut = distance_to(*mid - inward * step, cut, Members::Edges(&cut_edges))?;
        if next_cut >= here_cut - touch {
            continue;
        }
        // The point on `cut`'s cut edges that this edge faces must actually lie uncovered off `trimmed_x`.
        if distance_to(closest_cut.to, trimmed_x, Members::Faces(&trimmed_faces))? <= touch {
            continue;
        }
        // Map this edge and any boundary edges joined to it across face seams back to `x`'s rim.
        for run_mid in run_from(&trimmed_rim, k) {
            for ((omid, _), &oedge) in orig_rim.edges.iter().zip(&orig_rim.edge_ids) {
                if distance_to(run_mid, x, Members::Edges(&[oedge]))? <= touch {
                    first = first.or(Some(*mid));
                    if !at.contains(omid) {
                        at.push(*omid);
                    }
                    break;
                }
            }
        }
    }
    Ok(first.map(|first| CrossingShortSides { at, first, max_gap }))
}

/// Composes `trimmed_ext`'s history (over `[extended]`) with `extended`'s history (over `[x]`) so
/// the resulting body carries history directly over `[x]`.
fn compose_history(trimmed_ext: Body, extended: &Body, x: &Body) -> Body {
    let counts = crate::record::counts(&[x]);
    let history = trimmed_ext.history().cloned().zip(extended.history()).and_then(|(h, eh)| crate::boolean_record::composed(h.over(&[eh])));
    trimmed_ext.with_checked_history(history, &counts)
}

/// When `x` already crossed `other` (so it was trimmed without growing first), checks whether a
/// boundary edge of `trimmed_x` still stops short of `cut`'s cut line and leaves an open slot
/// (solidcraft#44302). When `extend` and `ShortSides::Every` are on, extends `x` at those original
/// boundary edges past the cut line and re-trims; if extending fails, keeps `(trimmed_x, cut)` and
/// returns a `FurtherSide` note naming the side left short.
#[allow(clippy::too_many_arguments)]
fn extend_crossing_short_sides(
    x: &Body,
    trimmed_x: Body,
    target: &Target,
    other: &Body,
    cut: Body,
    trim_ext: &dyn Fn(&Body) -> Result<Body>,
    recut: Option<&dyn Fn(&Body) -> Result<Body>>,
    extend: bool,
    sides: ShortSides,
    name: &'static str,
) -> Result<(Body, Body, Option<FurtherSide>, Option<Body>)> {
    if !extend || sides == ShortSides::Nearest || !on_one_surface(x) {
        return Ok((trimmed_x, cut, None, None));
    }
    let main = |cut: Body, at: Option<Vec3>, why: String| {
        Ok((
            trimmed_x.clone(),
            cut,
            Some(FurtherSide { surface: name, at, left_short: Some(why), nearest_let_go: false, there: OtherThere::Cut }),
            None,
        ))
    };
    let found = match crossing_short_sides(x, &trimmed_x, target, other, &cut) {
        Ok(Some(found)) => found,
        Ok(None) => return Ok((trimmed_x, cut, None, None)),
        Err(e) if halted(&e) => return Err(e),
        Err(e) => return main(cut, None, format!("its other sides can't be measured against the other's cut lines: {e}")),
    };
    let touch = touch_of(other).max(touch_of(x));
    let longest = x.size().max(1e-6) * 10.0;
    let mut d = (found.max_gap * 1.5).max(touch * 100.0).min(longest);
    let mut tried_tight = false;
    let mut last_err = String::from("extended, it still doesn't reach the line the other is cut along there");
    for _ in 0..5 {
        match crate::extend_surface(x, &found.at, &natural(ExtendLimit::Distance(d))) {
            Ok(extended) => {
                let trimmed_ext = match trim_ext(&extended) {
                    Ok(t) => compose_history(t, &extended, x),
                    Err(e) if halted(&e) => return Err(e),
                    Err(e) => {
                        last_err = said(&e);
                        if d < longest {
                            d = (d * 2.0).min(longest);
                            continue;
                        }
                        break;
                    }
                };
                let next_cut = match recut {
                    Some(f) => match f(&extended) {
                        Ok(c) => c,
                        Err(e) if halted(&e) => return Err(e),
                        Err(e) => {
                            last_err = format!("grown there too, the result can't be cut again or checked: {}", said(&e));
                            break;
                        }
                    },
                    None => cut.clone(),
                };
                match crossing_short_sides(x, &trimmed_ext, target, other, &next_cut) {
                    Ok(None) => {
                        let told =
                            FurtherSide { surface: name, at: Some(found.first), left_short: None, nearest_let_go: false, there: OtherThere::Cut };
                        return Ok((trimmed_ext, next_cut, Some(told), Some(extended)));
                    }
                    Ok(Some(still)) if d < longest => {
                        d = (d * 2.0).max(still.max_gap * 1.5).min(longest);
                    }
                    Ok(Some(_)) => break,
                    Err(e) if halted(&e) => return Err(e),
                    Err(e) => {
                        last_err = format!("grown there too, the result can't be cut again or checked: {}", said(&e));
                        break;
                    }
                }
            }
            Err(e) if halted(&e) => return Err(e),
            Err(e) => {
                last_err = format!("it can't be continued to the other: {}", said(&e));
                if !tried_tight && d > found.max_gap * 1.15 {
                    tried_tight = true;
                    d = (found.max_gap * 1.1).max(touch * 100.0);
                    continue;
                }
                break;
            }
        }
    }
    main(cut, Some(found.first), last_err)
}

/// Whether a boundary edge of `grown` lies on or ends at `other`, within [`touch_of`]: also along
/// `other`'s own side, where it is cut along no line ([`unmet_cuts`]).
fn ends_on(grown: &Body, other: &Body) -> Result<bool> {
    edges_touch(grown, &boundary(grown)?.ids, other, touch_of(other).max(touch_of(grown)))
}

/// The side of `x` (its boundary `rim`) facing the line `line` of `cut` ([`unmet_cuts`]): of
/// the boundary edges of `x` that head toward the target `gap` measures ([`heads_toward`]),
/// other than those at `passed` (by their middles: the side grown already, and [`beside_corner`]),
/// the one whose middle is nearest the line, and the edges that run on from it across the joins of
/// its faces ([`run_from`]), by their middles; `None` where no edge heads toward the target.
fn short_side_facing(
    x: &Body,
    rim: &Boundary,
    record: &solidcore_record::brep::Brep,
    gap: &Gap,
    cut: &Body,
    line: &[usize],
    passed: &[Vec3],
) -> Result<Option<Vec<Vec3>>> {
    let mut nearest: Option<(f64, usize)> = None;
    for (k, ((mid, _), edge)) in rim.edges.iter().zip(&rim.edge_ids).enumerate() {
        if passed.contains(mid) || !heads_toward(x, record, *edge, *mid, gap)? {
            continue;
        }
        let d = distance_to(*mid, cut, crate::distance::Members::Edges(line))?;
        if d.is_finite() && nearest.is_none_or(|(n, _)| d < n) {
            nearest = Some((d, k));
        }
    }
    Ok(nearest.map(|(_, k)| run_from(rim, k)))
}

/// Whether `x`, continued across its boundary edge `edge` (of `record`, its middle `mid`), comes
/// nearer the target `gap` measures: one [`STEP`] out across the edge, square to it within the
/// surface (back along the direction into its face, [`Body::edge_inward`], read from the face's
/// loop), the gap falls by more than [`touch_of`]. The step is at most half the gap at the edge,
/// so the point stepped to never lies past the target, where its gap would grow again: an end a
/// hair above the target still heads toward it. An edge of a hole (not its face's first loop,
/// as SMLib keeps them), which Extend refuses, or an edge with no direction into its face there,
/// heads nowhere.
fn heads_toward(x: &Body, record: &solidcore_record::brep::Brep, edge: usize, mid: Vec3, gap: &Gap) -> Result<bool> {
    let Some(e) = record.edges.get(edge) else { return Ok(false) };
    let Some(face) = e.uses.first().filter(|u| u.r#loop == 0).map(|u| u.face as usize) else { return Ok(false) };
    let inward = match x.edge_inward(edge, face) {
        Ok(v) => Vec3::from(v),
        Err(KernelError::Invalid(_) | KernelError::Failed(_)) => return Ok(false),
        Err(e) => return Err(e),
    };
    let here = gap.at(mid)?;
    let step = (x.size() * STEP).min(0.5 * here);
    Ok(gap.at(mid - inward * step)? < here - touch_of(x))
}

/// What a mutual trim keeps of `x`, which met the other as `m` ([`meet`]): `x` extended, where it
/// was (`own`); else its cut, or the whole of it where it ends on the other; and where the other,
/// a sheet, stopped short of it, what that sheet extended (`other`) makes of it ([`sheet_meet`]).
fn kept(x: &Body, m: Meet, own: Option<&Body>, other: Option<&Body>, keep: TrimKeep, name: &str) -> Result<Body> {
    if let Some(extended) = own {
        return Ok(extended.clone());
    }
    match (m, other) {
        (Meet::Cut(cut), _) => Ok(*cut),
        (Meet::Ends, _) => Ok(whole(x)),
        (Meet::Reaches, Some(sheet)) => match sheet_meet(x, sheet, keep, name)? {
            Meet::Cut(cut) => Ok(*cut),
            Meet::Ends => Ok(whole(x)),
            Meet::Reaches | Meet::Short => Err(KernelError::Invalid(format!("the other surface, extended, still does not reach the {name} surface"))),
        },
        (Meet::Reaches, None) => {
            Err(KernelError::Invalid(format!("the surfaces don't meet: the other one passes beside the {name} surface without reaching it")))
        }
        (Meet::Short, _) => Err(short_of(name)),
    }
}

/// `x` kept whole, each face its own.
fn whole(x: &Body) -> Body {
    crate::boolean_record::operand(x, 0, &crate::record::counts(&[x]))
}

/// How near a surface ends on the other: a millionth of its size.
pub(crate) fn touch_of(x: &Body) -> f64 {
    x.size() * 1e-6 + 1e-9
}

/// The refusal of a surface that stops short of the other without `extend`.
fn short_of(name: &str) -> KernelError {
    KernelError::Invalid(format!("the {name} surface does not reach the other one: extend it to meet"))
}

/// The refusal when the exact closest points of the two surfaces can't be measured.
fn unmeasured() -> KernelError {
    KernelError::Failed("mutual trim: the closest points of the two surfaces can't be measured".into())
}

/// How a surface meets the other's surface ([`relation`]).
#[derive(Debug)]
enum Relation {
    /// The tool crosses it: `x` split where it does.
    Crosses(Box<Body>),
    /// It ends on the tool.
    Ends,
    /// It stops short of the tool.
    Short,
}

/// `x` trimmed by `tool` where the tool crosses it; whole where it ends on the tool; extended to
/// the tool first (when `extend`) where it stops short of it.
fn cut_by(x: &Body, tool: &SplitTool, keep: TrimKeep, extend: bool, name: &str) -> Result<Body> {
    acted(x, tool, relation(x, tool)?, keep, extend, name)
}

/// What [`cut_by`] does once `x` meets `tool` as `r` says ([`relation`]).
fn acted(x: &Body, tool: &SplitTool, r: Relation, keep: TrimKeep, extend: bool, name: &str) -> Result<Body> {
    match r {
        Relation::Crosses(split) => keep_pieces(x, &split, tool, keep, nearest_faces),
        Relation::Ends => Ok(whole(x)),
        Relation::Short => grown(x, tool, extend, name).map(|g| g.body),
    }
}

/// `x` (the `name` surface) extended naturally up to `tool` at its edge nearest it, which it
/// stops short of; refused without `extend`.
fn grown(x: &Body, tool: &SplitTool, extend: bool, name: &str) -> Result<Grown> {
    if !extend {
        return Err(short_of(name));
    }
    let side = ToolSide::of(tool, x)?;
    let (_, edge) = nearest_boundary_edge(x, |p| Ok(side.at(p).abs()))?;
    Ok(Grown { body: crate::extend_surface(x, &[edge], &natural(ExtendLimit::UpTo(tool)))?, at: vec![edge] })
}

/// How `x` meets `tool`, the surface of a face continued where it ends inside `x`, by the B-rep
/// ([`face_meet`]): crossed where the split leaves pieces on both sides of the tool; ending on
/// it where it splits `x` only along a tangent contact, or where its boundary lies on it; else
/// short of it. A tool face that ends inside `x` and can't be continued past that edge is
/// refused saying why it wasn't continued ([`crate::splitface::split_if_crossed`]).
fn relation(x: &Body, tool: &SplitTool) -> Result<Relation> {
    Ok(match face_meet(x, tool, false)? {
        FaceMeet::Split(split) => {
            // A tangent tool can split a face along its contact line without
            // crossing it. Only pieces on both sides require a side selection;
            // otherwise the original surface ends on the tool and stays whole.
            let side = ToolSide::of(tool, x)?;
            let sides = face_sides(&split, &side)?;
            let touch = touch_of(x);
            if sides.iter().any(|s| *s > touch) && sides.iter().any(|s| *s < -touch) { Relation::Crosses(split) } else { Relation::Ends }
        }
        FaceMeet::Ends => Relation::Ends,
        FaceMeet::Short => Relation::Short,
    })
}

/// The boundary of a surface body: each edge one face uses once, by its middle (half-way along
/// its interval) and its two vertices (its index in `edge_ids`, in the same order), and its
/// index (`ids`, every such edge), and the points its interval ends at (`ends`, the corners);
/// the vertices where an edge two faces share ends (`joins`), and the middle of each such edge
/// (`seams`) with the faces that use it (`seam_faces`, one list each).
struct Boundary {
    edges: Vec<(Vec3, [u32; 2])>,
    edge_ids: Vec<usize>,
    ids: Vec<usize>,
    ends: Vec<Vec3>,
    joins: Vec<u32>,
    seams: Vec<Vec3>,
    seam_faces: Vec<Vec<usize>>,
}

fn boundary(x: &Body) -> Result<Boundary> {
    let record = crate::native::shared_brep_record(x)?;
    let mut b = Boundary {
        edges: Vec::new(),
        edge_ids: Vec::new(),
        ids: Vec::new(),
        ends: Vec::new(),
        joins: Vec::new(),
        seams: Vec::new(),
        seam_faces: Vec::new(),
    };
    for (k, e) in record.edges.iter().enumerate() {
        if e.uses.is_empty() {
            continue;
        }
        let curve = ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("trim: an edge's curve: {err}")))?;
        let mid = curve.point(0.5 * (e.interval[0] + e.interval[1]));
        if e.uses.len() >= 2 {
            b.joins.extend(e.vertices);
            if let Some(mid) = mid {
                b.seams.push(mid);
                b.seam_faces.push(e.uses.iter().map(|u| u.face as usize).collect());
            }
        } else {
            b.ids.push(k);
            if let Some(m) = mid {
                b.edges.push((m, e.vertices));
                b.edge_ids.push(k);
            }
            b.ends.extend(e.interval.iter().filter_map(|t| curve.point(*t)));
        }
    }
    Ok(b)
}

/// Of the boundary edges `edges`, the one whose middle is nearest the other surface by `gap` (a
/// point's distance from it): its gap and its place in `edges`.
fn nearest_of(edges: &[(Vec3, [u32; 2])], gap: impl Fn(Vec3) -> Result<f64>) -> Result<(f64, usize)> {
    let mut best: Option<(f64, usize)> = None;
    for (k, (mid, _)) in edges.iter().enumerate() {
        let d = gap(*mid)?;
        if d.is_finite() && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, k));
        }
    }
    best.ok_or_else(|| KernelError::Invalid("the surface has no boundary edge to extend".into()))
}

/// The boundary edge of `x` nearest the other surface, by `gap` ([`nearest_of`]): its gap, and
/// its middle.
fn nearest_boundary_edge(x: &Body, gap: impl Fn(Vec3) -> Result<f64>) -> Result<(f64, Vec3)> {
    let b = boundary(x)?;
    let (d, k) = nearest_of(&b.edges, gap)?;
    let mid = b.edges.get(k).map(|(mid, _)| *mid).ok_or_else(|| KernelError::Internal("trim: no boundary edge".into()))?;
    Ok((d, mid))
}

/// The side of a surface of several faces nearest the other surface, by `gap`: its boundary edge
/// nearest ([`nearest_of`]) and the boundary edges that run on from it across the joins of its
/// faces ([`run_edges`]), so that the side is extended all along, not on one face. The middle of
/// each.
fn nearest_boundary_run(x: &Body, gap: impl Fn(Vec3) -> Result<f64>) -> Result<Vec<Vec3>> {
    let b = boundary(x)?;
    let (_, first) = nearest_of(&b.edges, gap)?;
    Ok(run_from(&b, first))
}

/// The sides of a surface with boundary `rim` other than the one with the edge middles `at`, each
/// the places in `rim.edges` of its edges ([`run_edges`]), nearest the target first, by the least
/// `gap` of its middles.
fn other_sides(rim: &Boundary, at: &[Vec3], gap: &Gap) -> Result<Vec<Vec<usize>>> {
    let mut seen: Vec<usize> = rim.edges.iter().enumerate().filter(|(_, (mid, _))| at.contains(mid)).map(|(k, _)| k).collect();
    let mut sides: Vec<(f64, Vec<usize>)> = Vec::new();
    for first in 0..rim.edges.len() {
        if seen.contains(&first) {
            continue;
        }
        let run = run_edges(rim, first);
        let mut least = f64::INFINITY;
        for (mid, _) in run.iter().filter_map(|k| rim.edges.get(*k)) {
            least = least.min(gap.at(*mid)?);
        }
        seen.extend(&run);
        sides.push((least, run));
    }
    sides.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(sides.into_iter().map(|(_, run)| run).collect())
}

/// The boundary edge `first` of `b` and those that run on from it ([`run_edges`]): the middle of
/// each.
fn run_from(b: &Boundary, first: usize) -> Vec<Vec3> {
    run_edges(b, first).iter().filter_map(|k| b.edges.get(*k).map(|(mid, _)| *mid)).collect()
}

/// The boundary edge `first` of `b` (its place in `b.edges`) and the boundary edges that run on
/// from it across the joins of its faces (at an end of it where an edge two faces share ends, the
/// one other boundary edge there): their places.
fn run_edges(b: &Boundary, first: usize) -> Vec<usize> {
    let mut run = vec![first];
    let mut open: Vec<(usize, u32)> = b.edges.get(first).map(|(_, [s, e])| vec![(first, *s), (first, *e)]).unwrap_or_default();
    while let Some((from, v)) = open.pop() {
        if !b.joins.contains(&v) {
            continue;
        }
        let mut on = b.edges.iter().enumerate().filter(|(k, (_, ends))| *k != from && ends.contains(&v));
        let (Some((k, (_, [s, e]))), None) = (on.next(), on.next()) else { continue };
        if !run.contains(&k) {
            run.push(k);
            open.push((k, if *s == v { *e } else { *s }));
        }
    }
    run
}

/// Maximum distance (mm) along the nearest boundary edge run of `x` by `gap`, sampling 9 evenly
/// spaced points (including both endpoints) on each edge in the run.
fn edge_run_max_gap(x: &Body, gap: impl Fn(Vec3) -> Result<f64>) -> Result<f64> {
    let rim = boundary(x)?;
    let (_, first) = nearest_of(&rim.edges, &gap)?;
    let record = crate::native::shared_brep_record(x)?;
    let mut worst = 0.0_f64;
    let mut any = false;
    for edge in run_edges(&rim, first).iter().filter_map(|k| record.edges.get(*rim.edge_ids.get(*k)?)) {
        let curve = ExactCurve::read(edge.parameters()).map_err(|err| KernelError::Failed(format!("trim: an edge's curve: {err}")))?;
        let [t0, t1] = edge.interval;
        for step in 0..=8 {
            let t = t0 + (t1 - t0) * (step as f64 / 8.0);
            let Some(p) = curve.point(t) else { continue };
            let d = gap(p)?;
            if !d.is_finite() {
                return Err(unmeasured());
            }
            worst = worst.max(d);
            any = true;
        }
    }
    if !any {
        return Err(unmeasured());
    }
    Ok(worst)
}

/// Maximum gap (mm) all along `b`'s nearest boundary run to `target` (to its surface when `one`,
/// else to its faces).
fn second_edge_gap(b: &Body, target: &Body, one: bool) -> Result<f64> {
    if one {
        let tool = SplitTool::Face { body: target, face: 0 };
        let side = ToolSide::of(&tool, b)?;
        edge_run_max_gap(b, |p| Ok(side.at(p).abs()))
    } else {
        let faces: Vec<usize> = (0..target.face_count()).collect();
        edge_run_max_gap(b, |p| {
            Ok(crate::distance::point_closest(p, target, crate::distance::Members::Faces(&faces))?.ok_or_else(unmeasured)?.distance)
        })
    }
}

/// Whether `gap` is within the caller's allowed extension cap `max_gap` (allowing tiny
/// floating-point noise so an exact `0.01 mm` gap passes while anything above it is refused).
fn within_gap(gap: f64, max_gap: f64) -> bool {
    max_gap > 0.0 && gap <= max_gap * (1.0 + 1e-6) + 1e-9
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PointClass::{OnBoundary, Outside};
    use crate::history::{Change, FaceOrigin};
    use crate::{extrude_sheet, measure, patch_region, stitch};
    use cad_geom::det::DetMath;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::f64::consts::PI;

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-12)
    }

    fn rect(plane: &Plane, u0: f64, v0: f64, u1: f64, v1: f64) -> Body {
        let outer = Loop2::polygon(&[Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]);
        patch_region(plane, &Region2 { outer, holes: vec![] }).unwrap()
    }

    fn area(b: &Body) -> f64 {
        measure(b).unwrap().area
    }

    /// A trim that drops a piece keeps none of the lines its split cut along (they are the trim's
    /// cut, not lines split on purpose) and does not protect the result from regularisation, as
    /// before Delete Face kept a body's split lines (#31080's correction): the U-shaped sheet of
    /// [`regions_keep_what_the_points_pick`] trimmed by the plane y = 5, by side or by region,
    /// with or without lines of its own (its base split at x = 5).
    #[test]
    fn a_trim_keeps_no_split_lines() {
        let chain = vec![
            Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(0.0, 0.0) },
            Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
            Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
        ];
        let u = extrude_sheet(&Plane::XY, &[chain], 0.0, 10.0).unwrap();
        let base = u.face_at(Vec3::new(5.0, 0.0, 5.0), 1e-6).unwrap();
        let across = SplitTool::Plane(Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let split_u = crate::split_faces(&u, &[base], &across).unwrap();
        assert!(split_u.split_lines().is_some());
        let cut = SplitTool::Plane(Plane::new(Vec3::new(0.0, 5.0, 0.0), Vec3::X, Vec3::Z).unwrap());
        for (what, sheet) in [("plain", &u), ("split", &split_u)] {
            let side = trim(sheet, &cut, Vec3::new(0.0, 8.0, 5.0)).unwrap();
            let one = trim_keep(sheet, &cut, TrimKeep::Regions(&[Vec3::new(0.0, 8.0, 5.0)])).unwrap();
            for (how, trimmed) in [("side", side), ("region", one)] {
                assert!(trimmed.split_lines().is_none(), "{what} {how}: {:?}", trimmed.split_lines());
                assert!(!trimmed.regularization_protected, "{what} {how}");
            }
        }
    }

    /// A pick far from the sheet still finds the face nearest it. The sheet: the slanted strip
    /// (0, 0), (1, 0), (11, 10), (10, 10) and, apart from it, the square 4.5…5.5 × −0.5…0.5, on
    /// XY. The pick p = (R + 8, −(R − 1), 0), R a hundred times the sheet's size: the square is
    /// nearer (its corner (5.5, −0.5) at squared distance 2R² + 2R + 8.5, the strip's nearest
    /// point (5, 4) at 2R² + 10R + 13), but only the strip's box lies within R of p along x
    /// (8 past the box's side x = 11 against 2.5 past the square's x = 5.5): measured within R,
    /// only the strip would be measured, and taken as nearest.
    #[test]
    fn a_far_pick_finds_the_face_nearest_it() {
        let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(11.0, 10.0), Vec2::new(10.0, 10.0)]);
        let strip = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
        let square = rect(&Plane::XY, 4.5, -0.5, 5.5, 0.5);
        let both = stitch(&[&strip, &square], 0.0).unwrap();
        assert_eq!(both.face_count(), 2);
        let near = both.face_at(Vec3::new(5.0, 0.0, 0.0), 1e-6).unwrap();
        let r = both.size().max(1.0) * 100.0;
        let p = Vec3::new(r + 8.0, -(r - 1.0), 0.0);
        assert_eq!(nearest_faces(&both, &[p], &[]).unwrap(), vec![near]);
    }

    #[test]
    fn a_keep_pick_on_a_refused_record_reports_the_reason() {
        // The point is on the plate's top and 1 mm from the front wall. The wall's triangle
        // samples can be nearer than any sample of the top if the kernel refuses the record.
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 1.0)).unwrap();
        plate.ops.refuse(crate::body::OpsRefusal { why: "surface derive failed".into(), internal: false });
        let pick = Vec3::new(50.0, 1.0, 1.0);
        let result = nearest_faces(&plate, &[pick], &[]);
        assert!(matches!(&result, Err(KernelError::Failed(why)) if why.contains("surface derive failed")), "{result:?}");
    }

    /// A keep point whose distance to a region isn't measured is a failure, but in work that was
    /// stopped it is the stop: the caller must not read it as an answer about the point.
    #[test]
    fn a_keep_point_not_measured_in_stopped_work_is_the_stop() {
        let sheet = rect(&Plane::XY, 0.0, 0.0, 10.0, 10.0);
        let regions = [sheet.clone(), rect(&Plane::XY, 20.0, 0.0, 30.0, 10.0)];
        // Finite coordinates, but the distance exceeds f64::MAX.
        let picked = || regions_picked(&regions, &sheet, &[Vec3::new(-f64::MAX, -f64::MAX, 0.0)]);
        let failed = picked();
        assert!(matches!(&failed, Err(KernelError::Failed(why)) if why.contains("can't measure the distance")), "{failed:?}");
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let stopped = stop.within(picked);
        assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
    }

    #[test]
    fn an_unmeasurable_keep_pick_refuses_the_trim() {
        let sheet = rect(&Plane::XY, 0.0, 0.0, 100.0, 100.0);
        let cut = SplitTool::Plane(Plane::new(Vec3::new(0.0, 1.0, 0.0), Vec3::X, Vec3::Z).unwrap());
        let near = Vec3::new(50.0, 2.0, 0.0);
        let kept = trim_keep(&sheet, &cut, TrimKeep::Regions(&[near])).unwrap();
        assert_eq!((kept.face_count(), kept.edge_count(), kept.vertex_count(), kept.shell_count()), (1, 4, 4, 1));
        assert!(kept.planar_face(0).is_some());
        let bounds = kept.exact_bounds().unwrap();
        assert!(bounds.min.dist(Vec3::new(0.0, 1.0, 0.0)) < 1e-6, "{bounds:?}");
        assert!(bounds.max.dist(Vec3::new(100.0, 100.0, 0.0)) < 1e-6, "{bounds:?}");
        assert!((area(&kept) - 9_900.0).abs() < 1e-6);

        // Both coordinates are finite, but the diagonal distance to the sheet exceeds f64::MAX.
        let far = Vec3::new(-f64::MAX, -f64::MAX, 0.0);
        let error = trim_keep(&sheet, &cut, TrimKeep::Regions(&[near, far])).unwrap_err();
        assert!(matches!(&error, KernelError::Failed(why) if why.contains("can't measure the distance")), "{error:?}");
    }

    /// One pick on each of the 40 faces of a zigzag sheet, a tenth in from a fold, takes the face it
    /// lies on; a pick the kernel can't measure is `None` and leaves the others' answers. That only
    /// the faces near a pick are measured is solidcore's test
    /// (`the_nearest_faces_are_found_by_solving_only_those_near_a_point`).
    #[test]
    fn many_picks_take_the_faces_they_lie_on() {
        let n = 40_usize;
        let at = |i: usize| Vec2::new(10.0 * i as f64, if i.is_multiple_of(2) { 0.0 } else { 5.0 });
        let chain: Vec<Seg2> = (0..n).map(|i| Seg2::Line { a: at(i), b: at(i + 1) }).collect();
        let sheet = extrude_sheet(&Plane::XY, &[chain], 0.0, 20.0).unwrap();
        assert_eq!(sheet.face_count(), n);
        let mut picks: Vec<Vec3> = (0..n)
            .map(|i| {
                let p = at(i) + (at(i + 1) - at(i)) * 0.1;
                Vec3::new(p.x, p.y, 10.0)
            })
            .collect();
        let on: Vec<Option<usize>> = picks.iter().map(|p| sheet.face_at_point(*p).unwrap()).collect();
        assert!(on.iter().all(Option::is_some));
        assert_eq!(exact_nearest_faces(&sheet, &picks).unwrap(), on);
        picks.push(Vec3::new(f64::NAN, 0.0, 0.0));
        let mut with_bad = on;
        with_bad.push(None);
        assert_eq!(exact_nearest_faces(&sheet, &picks).unwrap(), with_bad);
    }

    /// A U-shaped sheet (legs x = 0 and x = 10, 10 high, a base along y = 0, 10 deep in z) cut
    /// by the plane y = 5: one side keeps both legs' tops, one region pick only one of them, two
    /// picks both again.
    #[test]
    fn regions_keep_what_the_points_pick() {
        let chain = vec![
            Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(0.0, 0.0) },
            Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
            Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
        ];
        let u = extrude_sheet(&Plane::XY, &[chain], 0.0, 10.0).unwrap();
        let cut = SplitTool::Plane(Plane::new(Vec3::new(0.0, 5.0, 0.0), Vec3::X, Vec3::Z).unwrap());
        let side = trim(&u, &cut, Vec3::new(0.0, 8.0, 5.0)).unwrap();
        assert!(rel(area(&side), 100.0) < 1e-9, "{}", area(&side));
        let one = trim_keep(&u, &cut, TrimKeep::Regions(&[Vec3::new(0.0, 8.0, 5.0)])).unwrap();
        assert!(rel(area(&one), 50.0) < 1e-9, "{}", area(&one));
        let both = trim_keep(&u, &cut, TrimKeep::Regions(&[Vec3::new(0.0, 8.0, 5.0), Vec3::new(10.0, 9.0, 2.0)])).unwrap();
        assert!(rel(area(&both), 100.0) < 1e-9, "{}", area(&both));
        // The base side is one region: its three faces hang together.
        let base = trim_keep(&u, &cut, TrimKeep::Regions(&[Vec3::new(5.0, 0.0, 5.0)])).unwrap();
        assert!(rel(area(&base), 200.0) < 1e-9 && base.face_count() == 3, "{}", area(&base));
        // Each kept face is a piece of the face it was cut from.
        let h = one.history().unwrap();
        assert_eq!(h.operands, 1);
        assert!(
            h.faces.iter().all(|f| f.change == Change::Modified && matches!(f.origins.as_slice(), [FaceOrigin::Face { operand: 0, .. }])),
            "{h:?}"
        );
    }

    /// A bent cutter crosses the square along y=3 for x=0..5 and y=3+0.4(x-5)
    /// for x=5..10. Its lower region is 5*3 + 5*(3+5)/2 = 35, upper 65.
    #[test]
    fn whole_sheet_trim_uses_every_face_with_its_boundaries() {
        let square = rect(&Plane::XY, 0.0, 0.0, 10.0, 10.0);
        let chain =
            vec![Seg2::Line { a: Vec2::new(-5.0, 3.0), b: Vec2::new(5.0, 3.0) }, Seg2::Line { a: Vec2::new(5.0, 3.0), b: Vec2::new(15.0, 7.0) }];
        let cutter = extrude_sheet(&Plane::XY, &[chain], -5.0, 5.0).unwrap();
        assert_eq!(cutter.face_count(), 2);
        for (point, expected) in [(Vec3::new(2.0, 1.0, 0.0), 35.0), (Vec3::new(2.0, 9.0, 0.0), 65.0)] {
            let trimmed = trim_sheet_keep(&square, &cutter, TrimKeep::Side(point)).unwrap();
            assert!(rel(area(&trimmed), expected) < 1e-9, "{} vs {expected}", area(&trimmed));
            let history = trimmed.history().unwrap();
            assert_eq!(history.operands, 1);
            assert!(history.faces.iter().all(|f| matches!(f.origins.as_slice(), [FaceOrigin::Face { operand: 0, face: 0 }])));
        }
        // In reverse, the original join remains traversable above the horizontal cut.
        let across = rect(&Plane::XY, -10.0, -10.0, 20.0, 20.0);
        let top = trim_sheet_keep(&cutter, &across, TrimKeep::Side(Vec3::new(2.0, 3.0, 2.0))).unwrap();
        assert_eq!(top.face_count(), 2);
        let expected = 5.0 * (10.0 + 116.0_f64.sqrt());
        assert!(rel(area(&top), expected) < 1e-9, "{} vs {expected}", area(&top));
    }

    /// A roof of two faces cuts the four walls of a closed square extrusion. Its height
    /// is 5 for x=0..5 and 5+0.2(x-5) for x=5..10. The two y walls contribute
    /// 2*(5*5+5*(5+6)/2), the x walls 10*5+10*6: lower area 215, upper 400-215=185.
    #[test]
    fn whole_sheet_trim_keeps_regions_across_a_closed_targets_seams() {
        let outline = Loop2::polygon(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]);
        let walls = extrude_sheet(&Plane::XY, &[outline.segs], 0.0, 10.0).unwrap();
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let roof =
            vec![Seg2::Line { a: Vec2::new(-5.0, 5.0), b: Vec2::new(5.0, 5.0) }, Seg2::Line { a: Vec2::new(5.0, 5.0), b: Vec2::new(15.0, 7.0) }];
        let cutter = extrude_sheet(&xz, &[roof], -15.0, 5.0).unwrap();
        assert_eq!((walls.face_count(), cutter.face_count()), (4, 2));
        for (point, expected) in [(Vec3::new(0.0, 5.0, 2.0), 215.0), (Vec3::new(0.0, 5.0, 8.0), 185.0)] {
            let trimmed = trim_sheet_keep(&walls, &cutter, TrimKeep::Side(point)).unwrap();
            assert_eq!(trimmed.face_count(), 4);
            assert!(rel(area(&trimmed), expected) < 1e-9, "{} vs {expected}", area(&trimmed));
        }
    }

    /// The profile `segs`, drawn x to the right and y up in the XZ plane, turned all the way about
    /// the z axis: a surface that closes on itself. The revolve makes it a solid;
    /// [`crate::as_surface`] empties it, as the model hands a closed surface body to a trim.
    fn turned(segs: Vec<Seg2>) -> Body {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let made = crate::revolve_sheet(&xz, &[segs], Vec2::ZERO, Vec2::Y, 0.0, 2.0 * PI).unwrap();
        assert!(!made.is_surface(), "it closes on itself");
        crate::as_surface(&made).unwrap()
    }

    /// The closed can of radius `r` about the z axis, from z = `z0` to `z1`.
    fn can(r: f64, z0: f64, z1: f64) -> Body {
        let at = [Vec2::new(0.0, z0), Vec2::new(r, z0), Vec2::new(r, z1), Vec2::new(0.0, z1)];
        turned(at.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect())
    }

    /// The flat square of side 30 across the z axis at height `z`.
    fn knife(z: f64) -> Body {
        rect(&Plane::new(Vec3::new(0.0, 0.0, z), Vec3::X, Vec3::Y).unwrap(), -15.0, -15.0, 15.0, 15.0)
    }

    /// A sheet of two faces across the z axis: z = 5 for x < 0, rising as 5 + 0.2x for x > 0.
    fn bent_knife() -> Body {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let roof =
            vec![Seg2::Line { a: Vec2::new(-15.0, 5.0), b: Vec2::new(0.0, 5.0) }, Seg2::Line { a: Vec2::new(0.0, 5.0), b: Vec2::new(15.0, 8.0) }];
        extrude_sheet(&xz, &[roof], -15.0, 15.0).unwrap()
    }

    /// A surface that closes on itself is trimmed by a whole sheet as an open one is (#35984). The
    /// can of radius 10 and height 20 is 100π top and bottom and 2π·10 round. Cut flat at z = 8 it
    /// leaves 100π + 160π = 260π below and 340π above, two faces each and one open rim. The bent
    /// sheet's cut is at z = 5 + 0.2·max(x, 0): the wall below it is 10·∫(5 + 2·max(cos θ, 0))dθ =
    /// 100π + 40, so 200π + 40 with the bottom. The sphere of radius 10 cut at z = 5 leaves a cap
    /// of 2π·10·5 = 100π, and the ring of radii 20 and 5 cut at z = 0 half of its 4π²·20·5.
    #[test]
    fn whole_sheet_trim_cuts_a_surface_that_closes_on_itself() {
        let tank = can(10.0, 0.0, 20.0);
        let ball = turned(vec![Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: -PI / 2.0, sweep: PI }]);
        let ring = turned(vec![Seg2::Arc { center: Vec2::new(20.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }]);
        let wide = rect(&Plane::XY, -40.0, -40.0, 40.0, 40.0);
        let (low, high) = (Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 20.0));
        for (name, x, cutter, keep, want, faces) in [
            ("can, below", &tank, knife(8.0), low, 260.0 * PI, 2),
            ("can, above", &tank, knife(8.0), high, 340.0 * PI, 2),
            ("can, below the bent sheet", &tank, bent_knife(), low, 200.0 * PI + 40.0, 2),
            ("can, above the bent sheet", &tank, bent_knife(), high, 400.0 * PI - 40.0, 2),
            ("ball", &ball, knife(5.0), Vec3::new(0.0, 0.0, 10.0), 100.0 * PI, 1),
            ("ring", &ring, wide, Vec3::new(20.0, 0.0, 5.0), 200.0 * PI * PI, 1),
        ] {
            let cut = trim_sheet_keep(x, &cutter, TrimKeep::Side(keep)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(rel(area(&cut), want) < 1e-9, "{name}: {} vs {want}", area(&cut));
            assert_eq!(cut.face_count(), faces, "{name}");
            assert!(cut.is_surface(), "{name}: an open surface body");
            let history = cut.history().unwrap();
            assert_eq!(history.operands, 1, "{name}");
            assert!(history.faces.iter().all(|f| matches!(f.origins.as_slice(), [FaceOrigin::Face { operand: 0, .. }])), "{name}");
        }
        // Both sides picked: the whole can, its wall in two.
        let both = trim_sheet_keep(&tank, &knife(8.0), TrimKeep::Regions(&[low, high])).unwrap();
        assert!(rel(area(&both), 600.0 * PI) < 1e-9 && both.face_count() == 4, "{}", area(&both));
        let says = |r: Result<Body>| r.err().map(|e| e.to_string()).unwrap_or_default();
        let missed = says(trim_sheet_keep(&tank, &knife(25.0), TrimKeep::Side(low)));
        assert!(missed.contains("does not part this surface"), "{missed}");
        // A solid block over z = 8 cuts the can as the flat square there does (#34048): 260π outside
        // it and 340π inside. The block itself holds material: it is no surface to trim.
        let block = crate::box_solid(Vec3::new(-15.0, -15.0, 8.0), Vec3::new(15.0, 15.0, 30.0)).unwrap();
        for (keep, want) in [(low, 260.0 * PI), (high, 340.0 * PI)] {
            let cut = trim_sheet_keep(&tank, &block, TrimKeep::Side(keep)).unwrap_or_else(|e| panic!("by the block: {e}"));
            assert!(rel(area(&cut), want) < 1e-9 && cut.face_count() == 2 && cut.is_surface(), "by the block: {} vs {want}", area(&cut));
        }
        let of_solid = says(trim_sheet_keep(&block, &knife(9.0), TrimKeep::Side(low)));
        assert!(of_solid.contains("takes a surface body"), "{of_solid}");
    }

    /// Two surfaces trim each other where one or both close on themselves (#35984), the closed one
    /// named first or second. The can and the flat square at z = 8 keep the can's 260π and the disc
    /// inside it, 100π, or 340π and the 900 - 100π round it. The bent sheet inside the can is half
    /// the disc flat and half tilted: 50π(1 + √1.04). The ball at z = 5 keeps its 100π cap and the
    /// disc of radius √75. A can of radius 5 from z = 10 to 30 goes through the first one's top:
    /// outside it are its own top and 10 of its wall, 125π, and the first keeps all but that hole,
    /// 575π.
    #[test]
    fn mutual_trim_cuts_a_surface_that_closes_on_itself() {
        let tank = can(10.0, 0.0, 20.0);
        let ball = turned(vec![Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: -PI / 2.0, sweep: PI }]);
        let low = Vec3::new(5.0, 0.0, 0.0);
        for (name, x, y, keep_x, keep_y, want_x, want_y) in [
            ("inside", &tank, knife(8.0), low, Vec3::new(1.0, 1.0, 8.0), 260.0 * PI, 100.0 * PI),
            ("outside", &tank, knife(8.0), Vec3::new(5.0, 0.0, 20.0), Vec3::new(14.0, 14.0, 8.0), 340.0 * PI, 900.0 - 100.0 * PI),
            ("bent", &tank, bent_knife(), low, Vec3::new(-1.0, 1.0, 5.0), 200.0 * PI + 40.0, 50.0 * PI * (1.0 + 1.04_f64.sqrt())),
            ("ball", &ball, knife(5.0), Vec3::new(0.0, 0.0, 10.0), Vec3::new(1.0, 1.0, 5.0), 100.0 * PI, 75.0 * PI),
            ("two cans", &tank, can(5.0, 10.0, 30.0), low, Vec3::new(1.0, 0.0, 30.0), 575.0 * PI, 125.0 * PI),
        ] {
            let (kx, ky) = (TrimKeep::Side(keep_x), TrimKeep::Side(keep_y));
            let (a, b) = mutual_trim(x, &y, kx, ky, false).unwrap_or_else(|e| panic!("{name}: {e}"));
            let (d, c) = mutual_trim(&y, x, ky, kx, false).unwrap_or_else(|e| panic!("{name}, turned about: {e}"));
            for (got, want) in [(&a, want_x), (&c, want_x), (&b, want_y), (&d, want_y)] {
                assert!(rel(area(got), want) < 1e-9, "{name}: {} vs {want}", area(got));
                assert!(got.is_surface(), "{name}: an open surface body");
            }
        }
        // The can has no edge to extend up to a sheet beside it.
        let above = mutual_trim(&tank, &knife(25.0), TrimKeep::Side(low), TrimKeep::Side(Vec3::new(1.0, 1.0, 25.0)), true);
        assert!(matches!(above, Err(KernelError::Invalid(_))), "{:?}", above.err());
    }

    /// The cubic continuation has x=4+12u, y=3+12u²-8u³ and is tangent to the line.
    /// At x=10, u=1/2, so the lower area is 4*3 +
    /// 12*[3u+4u³-2u⁴] from 0 to 1/2 = 34.5; the complement is 65.5.
    #[test]
    fn whole_sheet_trim_follows_a_spline_and_its_tangent_line() {
        let square = rect(&Plane::XY, 0.0, 0.0, 10.0, 10.0);
        let chain = vec![
            Seg2::Line { a: Vec2::new(-5.0, 3.0), b: Vec2::new(4.0, 3.0) },
            Seg2::Cubic { p0: Vec2::new(4.0, 3.0), p1: Vec2::new(8.0, 3.0), p2: Vec2::new(12.0, 7.0), p3: Vec2::new(16.0, 7.0) },
        ];
        let cutter = extrude_sheet(&Plane::XY, &[chain], -5.0, 5.0).unwrap();
        assert_eq!(cutter.face_count(), 2);
        // area() exposes an estimated quadrature accuracy, not a certified error bound.
        // Instead, certify the retained trim against polynomial points at u=1/8,1/4,3/8
        // and points on each side at x=7, where the exact boundary is y=3.625.
        let boundary = [Vec3::new(5.5, 3.171875, 0.0), Vec3::new(7.0, 3.625, 0.0), Vec3::new(8.5, 4.265625, 0.0)];
        let sides = [Vec3::new(7.0, 3.5, 0.0), Vec3::new(7.0, 3.75, 0.0)];
        for (point, expected) in [(Vec3::new(2.0, 1.0, 0.0), [OnBoundary, Outside]), (Vec3::new(2.0, 9.0, 0.0), [Outside, OnBoundary])] {
            let trimmed = trim_sheet_keep(&square, &cutter, TrimKeep::Side(point)).unwrap();
            assert_eq!(trimmed.face_count(), 1);
            assert_eq!(trimmed.classify_points(&boundary).unwrap(), [OnBoundary; 3]);
            assert_eq!(trimmed.classify_points(&sides).unwrap(), expected);
        }
        // In reverse, z=0 halves the straight extrusion: the same generatrix length L
        // gives original area 10L and kept area 5L, exactly half, with both faces retained.
        let across = rect(&Plane::XY, -10.0, -10.0, 20.0, 20.0);
        let top = trim_sheet_keep(&cutter, &across, TrimKeep::Side(Vec3::new(0.0, 3.0, 2.0))).unwrap();
        assert_eq!(top.face_count(), 2);
        for (x, y) in [(0.0, 3.0), (7.0, 3.625)] {
            let points = [Vec3::new(x, y, -2.0), Vec3::new(x, y, 0.0), Vec3::new(x, y, 2.0), Vec3::new(x, y, 5.0)];
            assert_eq!(top.classify_points(&points).unwrap(), [Outside, OnBoundary, OnBoundary, OnBoundary]);
        }
        let (lo, hi) = top.ops_body().unwrap().0.bounds().unwrap();
        let tolerance = top.tolerance();
        assert!(lo[2].abs() <= tolerance && (hi[2] - 5.0).abs() <= tolerance, "{lo:?}..{hi:?}");
    }

    /// A spline tool face (an extruded cubic) that runs 10 into the 40 square and stops there is
    /// continued straight past the edge it stops at (#32917), no longer refused as not reaching
    /// across (#19927). Test change: the extrusion's Ruled continuation is the extrusion itself
    /// (its rows along the extrusion are straight lines), so it trims the square as the same
    /// cubic extruded across it does: along x = 22.25, where the cubic crosses z = 0 (its
    /// middle, by symmetry: (20 + 3 * 23 + 3 * 23 + 20) / 8), keeping 22.25 * 40 = 890.
    #[test]
    fn a_tool_face_that_stops_inside_the_surface_is_continued_across_it() {
        let square = rect(&Plane::XY, 0.0, 0.0, 40.0, 40.0);
        let cubic = vec![Seg2::Cubic { p0: Vec2::new(20.0, -10.0), p1: Vec2::new(23.0, -3.0), p2: Vec2::new(23.0, 3.0), p3: Vec2::new(20.0, 10.0) }];
        let keep = Vec3::new(5.0, 20.0, 0.0);
        let short = extrude_sheet(&Plane::XZ, std::slice::from_ref(&cubic), -10.0, 10.0).unwrap();
        let cut = trim(&square, &SplitTool::Face { body: &short, face: 0 }, keep).unwrap();
        assert!(rel(area(&cut), 890.0) < 1e-6, "{}", area(&cut));
        let long = extrude_sheet(&Plane::XZ, &[cubic], -10.0, 50.0).unwrap();
        let cut = trim(&square, &SplitTool::Face { body: &long, face: 0 }, keep).unwrap();
        assert!(rel(area(&cut), 890.0) < 1e-6, "{}", area(&cut));
    }

    /// A 10 × 10 square cut by two sketch lines (x = 3 and x = 7): a side is no answer for two
    /// curves, so a point picks its region; two picks keep the two outer strips.
    #[test]
    fn several_curves_cut_regions() {
        let sq = rect(&Plane::XY, 0.0, 0.0, 10.0, 10.0);
        let lines = vec![
            vec![Seg2::Line { a: Vec2::new(3.0, -5.0), b: Vec2::new(3.0, 15.0) }],
            vec![Seg2::Line { a: Vec2::new(7.0, -5.0), b: Vec2::new(7.0, 15.0) }],
        ];
        let tool =
            SplitTool::Curves { plane: Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY }, curves: lines, along: None, one_curve: Vec::new() };
        let mid = trim(&sq, &tool, Vec3::new(5.0, 5.0, 0.0)).unwrap();
        assert!(rel(area(&mid), 40.0) < 1e-9, "{}", area(&mid));
        let outer = trim_keep(&sq, &tool, TrimKeep::Regions(&[Vec3::new(1.0, 5.0, 0.0), Vec3::new(9.0, 5.0, 0.0)])).unwrap();
        assert!(rel(area(&outer), 60.0) < 1e-9 && outer.face_count() == 2, "{}", area(&outer));
    }

    /// A line sketched 10 above a 20 × 20 sheet at x = 5, swept along (1, 0, −1): it meets the
    /// sheet at x = 15, so the side of x = 0 keeps 15 × 20. A direction along the sketch plane
    /// is refused.
    #[test]
    fn curves_swept_aslant() {
        let sq = rect(&Plane::XY, 0.0, 0.0, 20.0, 20.0);
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
        let curves = vec![vec![Seg2::Line { a: Vec2::new(5.0, -5.0), b: Vec2::new(5.0, 25.0) }]];
        let tool = SplitTool::Curves { plane, curves: curves.clone(), along: Some(Vec3::new(1.0, 0.0, -1.0)), one_curve: Vec::new() };
        let t = trim(&sq, &tool, Vec3::new(1.0, 5.0, 0.0)).unwrap();
        assert!(rel(area(&t), 300.0) < 1e-9, "{}", area(&t));
        let flat = SplitTool::Curves { plane, curves, along: Some(Vec3::X), one_curve: Vec::new() };
        assert!(trim(&sq, &flat, Vec3::new(1.0, 5.0, 0.0)).is_err());
    }

    /// The slot |x| ≤ 3 (a straight run z = 12…28 and round ends) sketched in front of a half
    /// cylinder (radius 10 about Z, y ≥ 0, 40 high) and swept along the sketch's normal: the
    /// piece inside it is ∫∫ R / √(R² − x²) dx dz over the slot (the straight run 16 · 2R·asin(3/R),
    /// the two round ends one disc), the piece outside the rest of 10π · 40.
    #[test]
    fn a_slot_projected_onto_a_cylinder() {
        let r: f64 = 10.0;
        let half = extrude_sheet(&Plane::XY, &[vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: PI }]], 0.0, 40.0).unwrap();
        let a: f64 = 3.0;
        let slot = vec![
            Seg2::Line { a: Vec2::new(a, 12.0), b: Vec2::new(a, 28.0) },
            Seg2::Arc { center: Vec2::new(0.0, 28.0), radius: a, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-a, 28.0), b: Vec2::new(-a, 12.0) },
            Seg2::Arc { center: Vec2::new(0.0, 12.0), radius: a, start: PI, sweep: PI },
        ];
        let front = Plane { y: Vec3::Z, ..Plane::XZ };
        let tool = SplitTool::Curves { plane: front, curves: vec![slot], along: None, one_curve: Vec::new() };
        // The round ends: x = a·sin φ, the disc's height 2a·cos φ, dx = a·cos φ dφ (Simpson).
        let n = 4000;
        let f = |phi: f64| 2.0 * a * a * phi.det_cos().det_powi(2) * r / (r * r - (a * phi.det_sin()).det_powi(2)).sqrt();
        let h = PI / n as f64;
        let ends = (0..=n)
            .map(|k| {
                let w = if k == 0 || k == n {
                    1.0
                } else if k % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                w * f(-PI / 2.0 + h * k as f64)
            })
            .sum::<f64>()
            * h
            / 3.0;
        let inside = 16.0 * 2.0 * r * (a / r).det_asin() + ends;
        let on = Vec3::new(0.0, r, 20.0);
        let kept = trim(&half, &tool, on).unwrap();
        eprintln!("slot on the cylinder: {} measured, {inside} analytic", area(&kept));
        // (Measured on meshes.)
        assert!(rel(area(&kept), inside) < 1e-3, "{} vs {inside}", area(&kept));
        let rest = trim(&half, &tool, Vec3::new(r, 0.0, 20.0)).unwrap();
        let all = PI * r * 40.0;
        assert!(rel(area(&rest), all - inside) < 1e-3, "{} vs {}", area(&rest), all - inside);
        let picked = trim_keep(&half, &tool, TrimKeep::Regions(&[on])).unwrap();
        assert!(rel(area(&picked), area(&kept)) < 1e-9);
    }

    /// The slot |x| ≤ 3 (a straight run z = 12…28 and round ends) sketched in the plane y = 20
    /// and dropped square onto a half cylinder (radius 10 about Z, y ≥ 0, 40 high). A point
    /// (x, 20, z) of the sketch has its foot on the cylinder at the angle atan2(20, x), at its own
    /// height, so a width 2w of the slot lands on the arc 2R·atan(w/d): the straight run covers
    /// 16 · 2R·atan(a/d), and the two round ends (w = √(a² − t²)) together
    /// 2πR·(√(a² + d²) − d), since ∫₀ᵃ atan(√(a² − t²)/d) dt = (π/2)(√(a² + d²) − d). The piece
    /// inside is their sum, 61.7033…, the piece outside the rest of 10π · 40. The sketch's own
    /// normal would carry the slot onto the wider arc 2R·asin(a/R) instead
    /// ([`a_slot_projected_onto_a_cylinder`]).
    ///
    /// The areas are SMLib's integrals over the trimmed faces (to a relative 1e-8). The slot's
    /// straight sides drop onto rulings exactly; its round ends lie within the curve tolerance
    /// (a millionth of the body's size, which is under 45) of their true drop and are no longer
    /// than the arcs they come from, 2πa together: the area is within 45e-6 · 2πa < 1e-3 of the
    /// closed form.
    #[test]
    fn a_slot_dropped_square_onto_a_cylinder() {
        let (r, a, d): (f64, f64, f64) = (10.0, 3.0, 20.0);
        let half = extrude_sheet(&Plane::XY, &[vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: PI }]], 0.0, 40.0).unwrap();
        let slot = vec![
            Seg2::Line { a: Vec2::new(a, 12.0), b: Vec2::new(a, 28.0) },
            Seg2::Arc { center: Vec2::new(0.0, 28.0), radius: a, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-a, 28.0), b: Vec2::new(-a, 12.0) },
            Seg2::Arc { center: Vec2::new(0.0, 12.0), radius: a, start: PI, sweep: PI },
        ];
        let front = Plane { origin: Vec3::new(0.0, d, 0.0), y: Vec3::Z, ..Plane::XZ };
        let inside = 32.0 * r * (a / d).det_atan() + 2.0 * PI * r * ((a * a + d * d).sqrt() - d);
        let all = PI * r * 40.0;
        let bound = 45e-6 * 2.0 * PI * a;
        let (on, beside) = (Vec3::new(0.0, r, 20.0), Vec3::new(r, 0.0, 20.0));
        let kept = trim_dropped_keep(&half, &front, std::slice::from_ref(&slot), TrimKeep::Side(on)).unwrap();
        assert_eq!(kept.face_count(), 1);
        assert!((area(&kept) - inside).abs() < bound, "{} vs {inside}", area(&kept));
        let rest = trim_dropped_keep(&half, &front, std::slice::from_ref(&slot), TrimKeep::Side(beside)).unwrap();
        assert!((area(&rest) - (all - inside)).abs() < bound, "{} vs {}", area(&rest), all - inside);
        // Both regions picked: the whole wall, in two faces.
        let both = trim_dropped_keep(&half, &front, std::slice::from_ref(&slot), TrimKeep::Regions(&[on, beside])).unwrap();
        assert_eq!(both.face_count(), 2);
        assert!(rel(area(&both), all) < 1e-9, "{}", area(&both));
        // Each piece is the cylinder's face, cut.
        for t in [&kept, &rest, &both] {
            let h = t.history().unwrap();
            assert_eq!(h.operands, 1);
            assert!(h.faces.iter().all(|f| matches!(f.origins.as_slice(), [FaceOrigin::Face { operand: 0, face: 0 }])), "{h:?}");
        }
        // A point on the slot's own edge picks neither side; a line that ends inside the wall
        // bounds nothing.
        let reach = (a * a + d * d).sqrt();
        let edge = Vec3::new(r * a / reach, r * d / reach, 20.0);
        let e = trim_dropped_keep(&half, &front, std::slice::from_ref(&slot), TrimKeep::Side(edge)).unwrap_err().to_string();
        assert!(e.contains("pick inside the region to keep"), "{e}");
        let slit = vec![vec![Seg2::Line { a: Vec2::new(-a, 20.0), b: Vec2::new(a, 20.0) }]];
        let e = trim_dropped_keep(&half, &front, &slit, TrimKeep::Side(on)).unwrap_err().to_string();
        assert!(e.contains("doesn't divide the surface"), "{e}");
        assert!(trim_dropped_keep(&half, &front, &[], TrimKeep::Side(on)).is_err());
        // A curve behind the half cylinder (y = -20 from the axis) has its feet on the half that
        // is not there: it lands on no face.
        let behind = Plane { origin: Vec3::new(0.0, -d, 0.0), y: Vec3::Z, ..Plane::XZ };
        let e = trim_dropped_keep(&half, &behind, std::slice::from_ref(&slot), TrimKeep::Side(on)).unwrap_err().to_string();
        assert!(e.contains("drops onto no face"), "{e}");
    }

    /// Two sketch lines that cross (x = 10 and y = 10, sketched 5 above the 20 × 20 square)
    /// dropped square onto it cut it into four squares of 100. Each line is its own chain, and
    /// the second splits the first's edge where they cross: a point keeps its own square alone,
    /// two points keep two. With them, a segment that ends inside the square bounds nothing:
    /// the trim is refused, not made without it.
    #[test]
    fn crossing_lines_dropped_square_part_four_regions() {
        let sq = rect(&Plane::XY, 0.0, 0.0, 20.0, 20.0);
        let above = Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY };
        let lines = vec![
            vec![Seg2::Line { a: Vec2::new(10.0, -5.0), b: Vec2::new(10.0, 25.0) }],
            vec![Seg2::Line { a: Vec2::new(-5.0, 10.0), b: Vec2::new(25.0, 10.0) }],
        ];
        for p in [Vec3::new(5.0, 5.0, 0.0), Vec3::new(15.0, 5.0, 0.0), Vec3::new(15.0, 15.0, 0.0), Vec3::new(5.0, 15.0, 0.0)] {
            let kept = trim_dropped_keep(&sq, &above, &lines, TrimKeep::Side(p)).unwrap();
            assert!(kept.face_count() == 1 && rel(area(&kept), 100.0) < 1e-9, "{p:?}: {}", area(&kept));
        }
        let two = trim_dropped_keep(&sq, &above, &lines, TrimKeep::Regions(&[Vec3::new(5.0, 5.0, 0.0), Vec3::new(15.0, 15.0, 0.0)])).unwrap();
        assert!(two.face_count() == 2 && rel(area(&two), 200.0) < 1e-9, "{}", area(&two));
        let mut with_slit = lines;
        with_slit.push(vec![Seg2::Line { a: Vec2::new(2.0, 3.0), b: Vec2::new(4.0, 3.0) }]);
        let e = trim_dropped_keep(&sq, &above, &with_slit, TrimKeep::Side(Vec3::new(5.0, 5.0, 0.0))).unwrap_err().to_string();
        assert!(e.contains("doesn't divide the surface"), "{e}");
    }

    /// Two 20 × 10 sheets crossing at right angles (z = 0 and x = 0, both y = 0…10) trimmed by
    /// each other, each keeping its x > 0 / z > 0 half, and stitched: an L of two faces sharing
    /// their edge, 200 in area.
    #[test]
    fn crossing_sheets_trim_each_other_into_an_l() {
        let a = rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0);
        let yz = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let b = rect(&yz, 0.0, -10.0, 10.0, 10.0);
        let (ta, tb) = mutual_trim(&a, &b, TrimKeep::Side(Vec3::new(5.0, 5.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 5.0)), false).unwrap();
        assert!(rel(area(&ta), 100.0) < 1e-9 && rel(area(&tb), 100.0) < 1e-9);
        let l = stitch(&[&ta, &tb], 0.0).unwrap();
        assert_eq!((l.face_count(), l.edge_count()), (2, 7), "one shared edge");
        assert!(rel(area(&l), 200.0) < 1e-9);
        assert!(l.is_surface());
        let bb = measure(&l).unwrap().bbox;
        assert!(bb.min.x.abs() < 1e-9 && bb.min.z.abs() < 1e-9 && (bb.max.x - 10.0).abs() < 1e-9 && (bb.max.z - 10.0).abs() < 1e-9, "{bb:?}");
        // The pieces are the sheets' faces.
        for t in [&ta, &tb] {
            let h = t.history().unwrap();
            assert!(matches!(h.faces[0].origins.as_slice(), [FaceOrigin::Face { operand: 0, face: 0 }]) && h.faces[0].change == Change::Modified);
        }
    }

    /// A sheet that stops 3 short of the other (x = 0, z = 3…10) is refused until extended to
    /// meet it; extended, the two still make the L.
    #[test]
    fn a_short_sheet_is_extended_to_meet() {
        let a = rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0);
        let yz = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let b = rect(&yz, 0.0, 3.0, 10.0, 10.0);
        let (ka, kb) = (TrimKeep::Side(Vec3::new(5.0, 5.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 5.0)));
        let e = mutual_trim(&a, &b, ka, kb, false).unwrap_err().to_string();
        assert!(e.contains("extend"), "{e}");
        let (ta, tb) = mutual_trim(&a, &b, ka, kb, true).unwrap();
        assert!(rel(area(&ta), 100.0) < 1e-9 && rel(area(&tb), 100.0) < 1e-6, "{} {}", area(&ta), area(&tb));
        let l = stitch(&[&ta, &tb], 0.0).unwrap();
        assert_eq!((l.face_count(), l.edge_count()), (2, 7));
    }

    /// A sheet crossed only inside it, every corner on one side of the other surface: a tube
    /// through the middle of a 20 × 20 sheet trims it to the disc or the ring picked, and an
    /// arch narrower than a sheet trims it to the strip under it.
    #[test]
    fn a_sheet_crossed_only_inside_is_trimmed() {
        let p = rect(&Plane::XY, -10.0, -10.0, 10.0, 10.0);
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = extrude_sheet(&Plane::XY, &[circle], -8.0, 8.0).unwrap();
        let above = TrimKeep::Side(Vec3::new(5.0, 0.0, 5.0));
        for (at, want) in [(Vec3::ZERO, 25.0 * PI), (Vec3::new(8.0, 8.0, 0.0), 400.0 - 25.0 * PI)] {
            let (tt, tp) = mutual_trim(&tube, &p, above, TrimKeep::Side(at), false).unwrap();
            assert!(rel(area(&tp), want) < 1e-6, "{} {want}", area(&tp));
            assert!(rel(area(&tt), 80.0 * PI) < 1e-6, "{}", area(&tt));
        }
        // A half-round arch of radius 5 along y, across a sheet from x = -10 to 10.
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let half = vec![Seg2::Arc { center: Vec2::new(0.0, -1.0), radius: 5.0, start: 0.0, sweep: PI }];
        let arch = extrude_sheet(&xz, &[half], -12.0, 12.0).unwrap();
        let top = rect(&Plane::XY, -10.0, -5.0, 10.0, 5.0);
        let chord = 2.0 * 24.0_f64.sqrt();
        let (_, strip) = mutual_trim(&arch, &top, TrimKeep::Side(Vec3::new(0.0, 0.0, 4.0)), TrimKeep::Side(Vec3::ZERO), false).unwrap();
        assert!(rel(area(&strip), 10.0 * chord) < 1e-6, "{}", area(&strip));
    }

    #[test]
    fn hostile_trims_are_refused() {
        let a = rect(&Plane::XY, 0.0, 0.0, 10.0, 10.0);
        let cut = SplitTool::Plane(Plane::new(Vec3::new(3.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        assert!(trim_keep(&a, &cut, TrimKeep::Regions(&[])).is_err());
        assert!(trim_keep(&a, &cut, TrimKeep::Regions(&[Vec3::new(f64::NAN, 0.0, 0.0)])).is_err());
        assert!(trim(&a, &cut, Vec3::new(f64::INFINITY, 0.0, 0.0)).is_err());
        let many = vec![Vec3::ZERO; MAX_PICKS + 1];
        assert!(trim_keep(&a, &cut, TrimKeep::Regions(&many)).is_err());
        let solid = crate::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        assert!(mutual_trim(&a, &solid, TrimKeep::Side(Vec3::ZERO), TrimKeep::Side(Vec3::ZERO), true).is_err());
        // The same on the path for surfaces of several faces.
        let floor = stitched_floor();
        let side = TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0));
        let msg = |r: Result<(Body, Body)>| r.err().map(|e| e.to_string()).unwrap_or_default();
        assert_eq!(msg(mutual_trim(&floor, &wall(), TrimKeep::Regions(&[]), side, true)), "invalid input: pick what to keep");
        let nan = [Vec3::new(f64::NAN, 6.0, 0.0)];
        assert_eq!(msg(mutual_trim(&floor, &wall(), TrimKeep::Regions(&nan), side, true)), "invalid input: a point to keep is not finite");
        assert_eq!(msg(mutual_trim(&floor, &floor, side, side, true)), "invalid input: a surface cannot trim itself");
        assert!(mutual_trim(&floor, &solid, side, side, true).is_err());
    }

    /// A floor stitched from two patches, x = -10…5 and 5…10 (y = 0…10).
    fn stitched_floor() -> Body {
        stitch(&[&rect(&Plane::XY, -10.0, 0.0, 5.0, 10.0), &rect(&Plane::XY, 5.0, 0.0, 10.0, 10.0)], 0.0).unwrap()
    }

    /// A wall of two faces: the polyline `a` `b` `c` swept z = `z0`…`z1`.
    fn bent(a: [f64; 2], b: [f64; 2], c: [f64; 2], z0: f64, z1: f64) -> Body {
        let (a, b, c) = (Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1]), Vec2::new(c[0], c[1]));
        let chain = vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: c }];
        let w = extrude_sheet(&Plane::XY, &[chain], z0, z1).unwrap();
        assert_eq!(w.face_count(), 2);
        w
    }

    /// The one face of `b` that `p` lies on.
    fn face_at(b: &Body, p: Vec3) -> usize {
        let on: Vec<usize> = (0..b.face_count())
            .filter(|f| crate::distance::point_closest(p, b, crate::distance::Members::Faces(&[*f])).unwrap().unwrap().distance < 1e-9)
            .collect();
        assert_eq!(on.len(), 1, "{p:?} lies on faces {on:?}");
        on[0]
    }

    /// The face of the operand that the face of `t` lying on `p` is a piece of.
    fn piece_at(t: &Body, p: Vec3) -> usize {
        let h = t.history().unwrap();
        match h.faces[face_at(t, p)].origins.as_slice() {
            [FaceOrigin::Face { operand: 0, face }] => *face,
            o => panic!("{o:?}"),
        }
    }

    /// The wall x = 0 (y = 0…10, z = -10…10), one face.
    fn wall() -> Body {
        rect(&Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap(), 0.0, -10.0, 10.0, 10.0)
    }

    /// The faces of the operand each face of `t` is a piece of, in order.
    fn pieces_of(t: &Body) -> Vec<usize> {
        let h = t.history().unwrap();
        assert_eq!(h.operands, 1);
        let mut faces: Vec<usize> = h
            .faces
            .iter()
            .map(|f| match f.origins.as_slice() {
                [FaceOrigin::Face { operand: 0, face }] => *face,
                o => panic!("{o:?}"),
            })
            .collect();
        faces.sort_unstable();
        faces
    }

    /// A floor stitched from two patches (x = -10…5 and 5…10, y = 0…10) and the wall x = 0 trim
    /// each other (#30995): the floor, cut where the wall's surface crosses its first face, keeps
    /// its x > 0 side, 5 × 10 of each patch, in two faces; the wall, cut by the whole floor, keeps
    /// its top half, 100. Stitched, they are an L of three faces, 200, as two single faces make.
    /// The same either way round.
    #[test]
    fn a_stitched_floor_and_a_wall_trim_each_other() {
        let floor = stitch(&[&rect(&Plane::XY, -10.0, 0.0, 5.0, 10.0), &rect(&Plane::XY, 5.0, 0.0, 10.0, 10.0)], 0.0).unwrap();
        assert_eq!(floor.face_count(), 2);
        let (kf, kw) = (TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)));
        let (tf, tw) = mutual_trim(&floor, &wall(), kf, kw, false).unwrap();
        let (tw2, tf2) = mutual_trim(&wall(), &floor, kw, kf, false).unwrap();
        for (tf, tw) in [(&tf, &tw), (&tf2, &tw2)] {
            assert_eq!((tf.face_count(), tw.face_count()), (2, 1));
            assert!(rel(area(tf), 100.0) < 1e-9 && rel(area(tw), 100.0) < 1e-9, "{} {}", area(tf), area(tw));
            // Each piece is the face it was cut from: both of the floor's, the wall's one.
            assert_eq!((pieces_of(tf), pieces_of(tw)), (vec![0, 1], vec![0]));
            let l = stitch(&[tf, tw], 0.0).unwrap();
            assert_eq!(l.face_count(), 3);
            assert!(rel(area(&l), 200.0) < 1e-9 && l.is_surface(), "{}", area(&l));
        }
    }

    /// A 20 × 10 floor with a Law extension 5 past x = 10 (two faces, 250) and the wall x = 0:
    /// the floor keeps x = 0…15, 150 in two faces, the wall its top half, 100; 250 stitched.
    #[test]
    fn a_law_extended_floor_and_a_wall_trim_each_other() {
        let law = ExtendOptions { mode: ExtendMode::Law, limit: ExtendLimit::Distance(5.0), neighbours: true, angle: 0.0, face: None };
        let floor = crate::extend_surface(&rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0), &[Vec3::new(10.0, 5.0, 0.0)], &law).unwrap();
        assert!(floor.face_count() == 2 && rel(area(&floor), 250.0) < 1e-9, "{}", area(&floor));
        let (tf, tw) =
            mutual_trim(&floor, &wall(), TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)), false).unwrap();
        assert_eq!((tf.face_count(), tw.face_count()), (2, 1));
        assert!(rel(area(&tf), 150.0) < 1e-9 && rel(area(&tw), 100.0) < 1e-9, "{} {}", area(&tf), area(&tw));
        assert_eq!(pieces_of(&tf), vec![0, 1]);
        let l = stitch(&[&tf, &tw], 0.0).unwrap();
        assert!(l.face_count() == 3 && rel(area(&l), 250.0) < 1e-9, "{}", area(&l));
    }

    /// A wall of two faces, the polyline (0, 0) (0, 10) (5, 15) swept z = -10…10, and the floor
    /// (x = -10…10, y = 0…10): the floor, cut by the whole wall (its first face crosses it, its
    /// second only touches its corner), keeps x > 0, 100; the wall, cut by the floor's surface
    /// on both its faces, keeps its top half, 10 × (10 + 5√2). Each piece is its face's.
    #[test]
    fn a_wall_of_two_faces_and_a_floor_trim_each_other() {
        let chain =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 10.0) }, Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(5.0, 15.0) }];
        let bent = extrude_sheet(&Plane::XY, &[chain], -10.0, 10.0).unwrap();
        assert_eq!(bent.face_count(), 2);
        let floor = rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0);
        let (tf, tw) = mutual_trim(&floor, &bent, TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)), false).unwrap();
        let top = 10.0 * (10.0 + 5.0 * 2.0_f64.sqrt());
        assert_eq!((tf.face_count(), tw.face_count()), (1, 2));
        assert!(rel(area(&tf), 100.0) < 1e-9 && rel(area(&tw), top) < 1e-9, "{} {} vs {top}", area(&tf), area(&tw));
        assert_eq!((pieces_of(&tf), pieces_of(&tw)), (vec![0], vec![0, 1]));
        assert!(measure(&tw).unwrap().bbox.min.z.abs() < 1e-9);
        let l = stitch(&[&tf, &tw], 0.0).unwrap();
        assert!(l.face_count() == 3 && rel(area(&l), 100.0 + top) < 1e-9, "{}", area(&l));
    }

    /// Both of several faces: the floor stitched at x = 5 and a wall bent at (0, 5), the polyline
    /// (0, 0) (0, 5) (2, 10) swept z = -10…10. The floor keeps what lies right of the bend line,
    /// 5 × 5 + (5 × 5 − 0.4 × 12.5) of its first patch and all 50 of its second, 95 in two faces;
    /// the wall keeps its top half, 10 × (5 + √29), in two faces. Stitched: four faces.
    #[test]
    fn two_sheets_of_several_faces_trim_each_other() {
        let floor = stitch(&[&rect(&Plane::XY, -10.0, 0.0, 5.0, 10.0), &rect(&Plane::XY, 5.0, 0.0, 10.0, 10.0)], 0.0).unwrap();
        let chain =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 5.0) }, Seg2::Line { a: Vec2::new(0.0, 5.0), b: Vec2::new(2.0, 10.0) }];
        let bent = extrude_sheet(&Plane::XY, &[chain], -10.0, 10.0).unwrap();
        let (tf, tw) = mutual_trim(&floor, &bent, TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 3.0, 6.0)), false).unwrap();
        let top = 10.0 * (5.0 + 29.0_f64.sqrt());
        assert_eq!((tf.face_count(), tw.face_count()), (2, 2));
        assert!(rel(area(&tf), 95.0) < 1e-9 && rel(area(&tw), top) < 1e-9, "{} {} vs {top}", area(&tf), area(&tw));
        assert_eq!((pieces_of(&tf), pieces_of(&tw)), (vec![0, 1], vec![0, 1]));
        let l = stitch(&[&tf, &tw], 0.0).unwrap();
        assert!(l.face_count() == 4 && rel(area(&l), 95.0 + top) < 1e-9, "{}", area(&l));
    }

    /// The wall of two faces stopping 3 above the floor (z = 3…10) is refused until extended;
    /// extended, its whole foot (both faces') comes down to the floor's surface, 10 × (10 + 5√2),
    /// and the floor, cut where the extended wall ends on it, keeps 100. A stitched floor short of
    /// the one-face wall (x = 3…10, parted at x = 5) is extended up to it in turn: 100 again.
    #[test]
    fn a_short_sheet_of_several_faces_is_extended_to_meet() {
        let chain =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 10.0) }, Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(5.0, 15.0) }];
        let short = extrude_sheet(&Plane::XY, &[chain], 3.0, 10.0).unwrap();
        let floor = rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0);
        let (kf, kw) = (TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)));
        let e = mutual_trim(&floor, &short, kf, kw, false).unwrap_err().to_string();
        assert_eq!(e, "invalid input: the second surface does not reach the other one: extend it to meet");
        let top = 10.0 * (10.0 + 5.0 * 2.0_f64.sqrt());
        for (tf, tw) in [mutual_trim(&floor, &short, kf, kw, true).unwrap(), {
            let (tw, tf) = mutual_trim(&short, &floor, kw, kf, true).unwrap();
            (tf, tw)
        }] {
            assert!(rel(area(&tf), 100.0) < 1e-9 && rel(area(&tw), top) < 1e-6, "{} {} vs {top}", area(&tf), area(&tw));
            assert!(measure(&tw).unwrap().bbox.min.z.abs() < 1e-6);
            let l = stitch(&[&tf, &tw], 0.0).unwrap();
            assert_eq!(l.face_count(), 3);
        }
        let near = stitch(&[&rect(&Plane::XY, 3.0, 0.0, 5.0, 10.0), &rect(&Plane::XY, 5.0, 0.0, 10.0, 10.0)], 0.0).unwrap();
        let (tf, tw) = mutual_trim(&near, &wall(), kf, kw, true).unwrap();
        assert!(rel(area(&tf), 100.0) < 1e-6 && rel(area(&tw), 100.0) < 1e-9, "{} {}", area(&tf), area(&tw));
        assert!(measure(&tf).unwrap().bbox.min.x.abs() < 1e-6);
    }

    /// The issue's two inputs together: the stitched floor and the wall of two faces, (0, 0)
    /// (0, 10) (5, 15) swept z = -10…10. The floor lies on one plane, so it cuts the wall as one
    /// face does, with its plane: the wall keeps its top half on both faces, 10 × (10 + 5√2), not
    /// the whole wall the floor's own sheet (crossing only the first face) would leave. The floor
    /// keeps x = 0…10, 100, the piece of x = 0…5 from its first patch.
    #[test]
    fn a_stitched_floor_cuts_a_bent_wall_with_its_plane() {
        let (kf, kw) = (TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)));
        let (floor, w) = (stitched_floor(), bent([0.0, 0.0], [0.0, 10.0], [5.0, 15.0], -10.0, 10.0));
        let (tf, tw) = mutual_trim(&floor, &w, kf, kw, false).unwrap();
        let top = 10.0 * (10.0 + 5.0 * 2.0_f64.sqrt());
        assert!(rel(area(&tf), 100.0) < 1e-9 && rel(area(&tw), top) < 1e-9, "{} {} vs {top}", area(&tf), area(&tw));
        assert!(measure(&tf).unwrap().bbox.min.x.abs() < 1e-9 && measure(&tw).unwrap().bbox.min.z.abs() < 1e-9);
        // Each kept face is a piece of the input face it lies on, and the two of each differ.
        for (t, input, at) in
            [(&tf, &floor, [Vec3::new(2.5, 5.0, 0.0), Vec3::new(7.5, 5.0, 0.0)]), (&tw, &w, [Vec3::new(0.0, 5.0, 5.0), Vec3::new(2.5, 12.5, 5.0)])]
        {
            let pieces = at.map(|p| piece_at(t, p));
            assert_eq!(pieces, at.map(|p| face_at(input, p)));
            assert_ne!(pieces[0], pieces[1]);
        }
        let l = stitch(&[&tf, &tw], 0.0).unwrap();
        assert!(l.face_count() == 4 && rel(area(&l), 100.0 + top) < 1e-9, "{} {}", l.face_count(), area(&l));
    }

    /// A stitched floor narrower than the wall (y = 2…8) cuts the wall x = 0 with its plane, as
    /// the same floor in one face does: the wall keeps its top half, 100, not the whole of it;
    /// the floor keeps x = 0…10, 60.
    #[test]
    fn a_narrow_stitched_floor_cuts_the_whole_wall() {
        let floor = stitch(&[&rect(&Plane::XY, -10.0, 2.0, 5.0, 8.0), &rect(&Plane::XY, 5.0, 2.0, 10.0, 8.0)], 0.0).unwrap();
        let (tf, tw) =
            mutual_trim(&floor, &wall(), TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)), false).unwrap();
        assert!(rel(area(&tf), 60.0) < 1e-9 && rel(area(&tw), 100.0) < 1e-9, "{} {}", area(&tf), area(&tw));
        assert!(measure(&tw).unwrap().bbox.min.z.abs() < 1e-9 && measure(&tf).unwrap().bbox.min.x.abs() < 1e-9);
    }

    /// A wall of two faces, (0, 2) (0, 6) (2, 8), standing through the middle of a floor without
    /// reaching its edges meets the floor only inside it: refused, not the whole floor handed
    /// back. The same with the wall stopping short and extended down to the floor.
    #[test]
    fn a_sheet_that_crosses_without_parting_is_refused() {
        let floor = rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0);
        let (kf, kw) = (TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 4.0, 6.0)));
        let inside = "invalid input: the other surface meets the first surface only inside it and does not cut it through: make it reach across the first surface, or end on its edge";
        let through = bent([0.0, 2.0], [0.0, 6.0], [2.0, 8.0], -10.0, 10.0);
        assert_eq!(mutual_trim(&floor, &through, kf, kw, false).unwrap_err().to_string(), inside);
        let short = bent([0.0, 2.0], [0.0, 6.0], [2.0, 8.0], 3.0, 10.0);
        let e = mutual_trim(&floor, &short, kf, kw, true).unwrap_err().to_string();
        assert_eq!(
            e,
            "invalid input: the other surface meets the first surface only inside it and does not cut it through: make it reach across the first surface, or end on its edge"
        );
    }

    /// A floor stitched where the wall x = 0 stands (x = -10…0 and 0…10): the wall runs along the
    /// floor's join and splits no face, yet parts it. The floor keeps its x > 0 patch whole,
    /// 100; the wall its top half, 100. With `extend` the same.
    #[test]
    fn a_cut_along_a_join_parts_the_surface() {
        let floor = stitch(&[&rect(&Plane::XY, -10.0, 0.0, 0.0, 10.0), &rect(&Plane::XY, 0.0, 0.0, 10.0, 10.0)], 0.0).unwrap();
        let (kf, kw) = (TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)));
        for extend in [false, true] {
            let (tf, tw) = mutual_trim(&floor, &wall(), kf, kw, extend).unwrap();
            assert_eq!(tf.face_count(), 1);
            assert!(rel(area(&tf), 100.0) < 1e-9 && rel(area(&tw), 100.0) < 1e-9, "{} {}", area(&tf), area(&tw));
            assert_eq!(piece_at(&tf, Vec3::new(5.0, 5.0, 0.0)), face_at(&floor, Vec3::new(5.0, 5.0, 0.0)));
            assert!(measure(&tw).unwrap().bbox.min.z.abs() < 1e-9);
        }
    }

    /// A floor (x = 3…10) short of a wall of two faces bent away from it, (0, 0) (0, 10)
    /// (-5, 15): both wall faces are 3 from it, and the slanted one's plane crosses the floor,
    /// yet the floor is the surface that stops short. Refused without `extend`; extended, the
    /// floor reaches x = 0, 100, and the wall keeps its top half, 10 × (10 + 5√2).
    #[test]
    fn a_surface_short_of_a_bent_wall_is_extended() {
        let floor = rect(&Plane::XY, 3.0, 0.0, 10.0, 10.0);
        let w = bent([0.0, 0.0], [0.0, 10.0], [-5.0, 15.0], -10.0, 10.0);
        let (kf, kw) = (TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)));
        let e = mutual_trim(&floor, &w, kf, kw, false).unwrap_err().to_string();
        assert_eq!(e, "invalid input: the first surface does not reach the other one: extend it to meet");
        let top = 10.0 * (10.0 + 5.0 * 2.0_f64.sqrt());
        let (tf, tw) = mutual_trim(&floor, &w, kf, kw, true).unwrap();
        assert!(rel(area(&tf), 100.0) < 1e-6 && rel(area(&tw), top) < 1e-9, "{} {} vs {top}", area(&tf), area(&tw));
        assert!(measure(&tf).unwrap().bbox.min.x.abs() < 1e-6 && measure(&tw).unwrap().bbox.min.z.abs() < 1e-9);
    }

    /// The bent wall stopping 3 above the stitched floor is extended down to the floor's plane,
    /// as over a floor of one face: its second face hangs past the floor's edge y = 10 and still
    /// comes down. The wall: 10 × (10 + 5√2) down to z = 0; the floor: x = 0…10, 100.
    #[test]
    fn a_short_wall_comes_down_to_a_stitched_floor() {
        let short = bent([0.0, 0.0], [0.0, 10.0], [5.0, 15.0], 3.0, 10.0);
        let (kf, kw) = (TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)));
        let top = 10.0 * (10.0 + 5.0 * 2.0_f64.sqrt());
        let (tf, tw) = mutual_trim(&stitched_floor(), &short, kf, kw, true).unwrap();
        assert!(rel(area(&tf), 100.0) < 1e-9 && rel(area(&tw), top) < 1e-6, "{} {} vs {top}", area(&tf), area(&tw));
        assert!(measure(&tf).unwrap().bbox.min.x.abs() < 1e-6 && measure(&tw).unwrap().bbox.min.z.abs() < 1e-6);
    }

    /// Picks as regions on the path for several faces are by the exact faces: two points 0.3
    /// right of the cut keep the floor's x > 0 side, 100 in two faces, and two on the wall's
    /// lower half keep it, 100.
    #[test]
    fn region_picks_take_the_exact_nearest_face() {
        let (pf, pw) = ([Vec3::new(0.3, 9.5, 0.0), Vec3::new(0.3, 9.6, 0.0)], [Vec3::new(0.0, 6.0, -6.0), Vec3::new(0.0, 7.0, -6.0)]);
        let (tf, tw) = mutual_trim(&stitched_floor(), &wall(), TrimKeep::Regions(&pf), TrimKeep::Regions(&pw), false).unwrap();
        assert_eq!(tf.face_count(), 2);
        assert!(rel(area(&tf), 100.0) < 1e-9 && rel(area(&tw), 100.0) < 1e-9, "{} {}", area(&tf), area(&tw));
        let (bf, bw) = (measure(&tf).unwrap().bbox, measure(&tw).unwrap().bbox);
        assert!(bf.min.x.abs() < 1e-9 && rel(bf.max.x, 10.0) < 1e-9 && bw.max.z.abs() < 1e-9, "{bf:?} {bw:?}");
    }

    /// #38879: the faces at many points of a pleated sheet, measured in one call, are those that
    /// measuring each face for each point finds, on the sheet, off it and far from it.
    #[test]
    fn the_faces_at_many_points_are_found_in_one_call() {
        let at = |k: usize| Vec2::new(k as f64, (k % 2) as f64);
        let chain = (0..40).map(|k| Seg2::Line { a: at(k), b: at(k + 1) }).collect();
        let sheet = extrude_sheet(&Plane::XY, &[chain], 0.0, 5.0).unwrap();
        let faces = sheet.face_count();
        assert_eq!(faces, 40);
        let points = [
            Vec3::new(0.5, 0.5, 2.0),
            Vec3::new(17.25, 0.75, 4.0),
            Vec3::new(39.5, 0.5, 1.0),
            Vec3::new(20.3, 3.0, 9.0),
            Vec3::new(-4000.0, 10.0, 2.0),
        ];
        let one_by_one = |p: Vec3| -> Vec<f64> {
            let to = |f: usize| crate::distance::point_closest(p, &sheet, crate::distance::Members::Faces(&[f])).unwrap().unwrap().distance;
            (0..faces).map(to).collect()
        };
        let together = crate::distance::points_to_every_face(&points, &sheet).unwrap().unwrap();
        let mut nearest = Vec::new();
        for (p, row) in points.iter().zip(&together) {
            let alone = one_by_one(*p);
            assert!(row.len() == faces && row.iter().zip(&alone).all(|(a, b)| (a - b).abs() <= 1e-9 * b.max(1.0)), "{p:?}: {row:?} {alone:?}");
            nearest.push((0..faces).min_by(|a, b| alone[*a].total_cmp(&alone[*b])).unwrap());
        }
        assert_eq!(closest_faces(&sheet, &points, &vec![0; faces]).unwrap(), nearest);
        // Each face a region of its own: a point on a fold is on the cut between two.
        let each: Vec<usize> = (0..faces).collect();
        assert!(closest_faces(&sheet, &[Vec3::new(7.0, 1.0, 2.0)], &each).is_err());
    }

    /// A sheet cut by several others in turn (#41914). A V over (-10, 10), (0, 0), (10, 10), 10
    /// high, cut along y = 5 and x = 1: the first leaves the tops of both legs, 5√2 long each, the
    /// second crosses the right leg at (1, 1), below them. A point on the left top keeps that top
    /// alone, whichever cut is first: the second passes by what the first left, whose right top
    /// lies on its other side.
    #[test]
    fn a_part_the_next_sheet_passes_by_keeps_its_side_of_it() {
        let v = bent([-10.0, 10.0], [0.0, 0.0], [10.0, 10.0], 0.0, 10.0);
        let across = rect(&Plane { origin: Vec3::new(0.0, 5.0, 0.0), x: Vec3::X, y: Vec3::Z }, -20.0, 0.0, 20.0, 10.0);
        let along = rect(&Plane { origin: Vec3::new(1.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z }, -20.0, 0.0, 20.0, 10.0);
        let keep = TrimKeep::Side(Vec3::new(-8.0, 8.0, 5.0));
        let whatever = TrimKeep::Side(Vec3::new(15.0, 15.0, 5.0));
        for tools in [[&across, &along], [&along, &across]] {
            let mut part = v.clone();
            for tool in tools {
                let (cut, apart, _) = mutual_trim_part(&part, &v, tool, keep, whatever, false, ShortSides::Every).unwrap();
                assert!(!apart, "the V reaches both");
                part = cut;
            }
            let want = 50.0 * 2.0_f64.sqrt();
            assert!((area(&part) - want).abs() < 1e-9 * want && part.face_count() == 1, "{}", area(&part));
            assert_eq!(part.history().unwrap().faces.len(), 1);
        }
        // The part left of y = 5 lies on one side of x = 1: a point on the other keeps nothing.
        let (tops, ..) =
            mutual_trim_part(&v, &v, &across, TrimKeep::Regions(&[Vec3::new(-8.0, 8.0, 5.0)]), whatever, false, ShortSides::Every).unwrap();
        assert!(mutual_trim_part(&tops, &v, &along, TrimKeep::Side(Vec3::new(8.0, 8.0, 5.0)), whatever, false, ShortSides::Every).is_err());
        // A sheet the V itself doesn't reach is refused, not passed by.
        let far = rect(&Plane { origin: Vec3::new(0.0, 30.0, 0.0), x: Vec3::X, y: Vec3::Z }, -20.0, 0.0, 20.0, 10.0);
        let e = mutual_trim_part(&tops, &v, &far, keep, whatever, false, ShortSides::Every).unwrap_err().to_string();
        assert_eq!(e, "invalid input: the first surface does not reach the other one: extend it to meet");
    }

    /// Both of several faces, the other sides picked: the floor keeps x < the bend line, 200 - 95
    /// = 105 (x = -10…2), the wall its lower half, 10 × (5 + √29) (z = -10…0).
    #[test]
    fn two_sheets_of_several_faces_keep_the_other_sides() {
        let (tf, tw) = mutual_trim(
            &stitched_floor(),
            &bent([0.0, 0.0], [0.0, 5.0], [2.0, 10.0], -10.0, 10.0),
            TrimKeep::Side(Vec3::new(-7.0, 6.0, 0.0)),
            TrimKeep::Side(Vec3::new(0.0, 3.0, -6.0)),
            false,
        )
        .unwrap();
        let low = 10.0 * (5.0 + 29.0_f64.sqrt());
        assert!(rel(area(&tf), 105.0) < 1e-9 && rel(area(&tw), low) < 1e-9, "{} {} vs {low}", area(&tf), area(&tw));
        let (bf, bw) = (measure(&tf).unwrap().bbox, measure(&tw).unwrap().bbox);
        assert!(rel(bf.min.x, -10.0) < 1e-9 && rel(bf.max.x, 2.0) < 1e-9 && bw.max.z.abs() < 1e-9 && rel(bw.min.z, -10.0) < 1e-9, "{bf:?} {bw:?}");
    }

    /// `a` and `b` trimmed by each other, extended at every side ([`mutual_trim_noted`]), and of each
    /// whether a side of it was left short.
    fn at_every_side(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep) -> (Body, Body, [bool; 2]) {
        let (ta, tb, further) = mutual_trim_noted(a, b, keep_a, keep_b, true, ShortSides::Every).unwrap();
        let left_short = ["first", "second"].map(|name| further.iter().any(|side| side.surface == name && side.left_short.is_some()));
        (ta, tb, left_short)
    }

    /// A folded sheet short of a floor at both ends (#37815): (x, z) = (−6, 2) (0, 8) (5, 1.5),
    /// y = 2…8, over the floor z = 0. Its sides run on to z = 0 at x = −8 (slope 1 from (0, 8))
    /// and x = 5 · 8 / 6.5 = 80/13, so the sheet is 6 · (8√2 + √((80/13)² + 8²)) and the floor
    /// between them 6 · (8 + 80/13). The same for the sheet already past the floor, (−9, −1)
    /// (0, 8) (7, −1.1), whose second side crosses z = 0 at 7 · 8 / 9.1 = 80/13 too. A floor
    /// under the left end only, x = −20…−3, keeps x = −8…−3: 30.
    ///
    /// With the second side an arc instead, centre (3, 5), radius 3√2, from (0, 8) over to
    /// (6, 2): it heads down, but its circle stays above z = 5 − 3√2 > 0. The line side, from
    /// (−7, 1), is extended to x = −8 and the arc is left as it was, which is said: the sheet
    /// is 6 · (8√2 + 3√2 π), and the floor keeps x = −8…20, 168.
    #[test]
    fn every_end_of_a_folded_sheet_short_of_a_floor_is_extended() {
        let xz = Plane::new(Vec3::new(0.0, 8.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let folded = |chain: Vec<Seg2>| extrude_sheet(&xz, &[chain], 0.0, 6.0).unwrap();
        let both = 6.0 * (8.0 * 2.0_f64.sqrt() + ((80.0_f64 / 13.0) * (80.0 / 13.0) + 64.0).sqrt());
        let kw = TrimKeep::Side(Vec3::new(0.0, 5.0, 8.0));
        let wide = rect(&Plane::XY, -20.0, 2.0, 20.0, 8.0);
        let left = rect(&Plane::XY, -20.0, 2.0, -3.0, 8.0);
        let short = folded(vec![line((-6.0, 2.0), (0.0, 8.0)), line((0.0, 8.0), (5.0, 1.5))]);
        let past = folded(vec![line((-9.0, -1.0), (0.0, 8.0)), line((0.0, 8.0), (7.0, -1.1))]);
        let cases = [
            (&wide, &short, Vec3::new(0.0, 5.0, 0.0), 6.0 * (8.0 + 80.0 / 13.0)),
            (&wide, &past, Vec3::new(0.0, 5.0, 0.0), 6.0 * (8.0 + 80.0 / 13.0)),
            (&left, &short, Vec3::new(-5.0, 5.0, 0.0), 30.0),
        ];
        for (floor, sheet, at, want) in cases {
            let (ts, tf, missed) = at_every_side(sheet, floor, kw, TrimKeep::Side(at));
            assert!(rel(area(&ts), both) < 1e-6 && rel(area(&tf), want) < 1e-6, "{} {} vs {both} {want}", area(&ts), area(&tf));
            assert!(measure(&ts).unwrap().bbox.min.z > -1e-6);
            assert_eq!(missed, [false, false]);
        }
        let arc = Seg2::Arc { center: Vec2::new(3.0, 5.0), radius: 3.0 * 2.0_f64.sqrt(), start: 3.0 * PI / 4.0, sweep: -PI };
        let hooked = folded(vec![line((-7.0, 1.0), (0.0, 8.0)), arc]);
        let (tf, ts, missed) = at_every_side(&wide, &hooked, TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)), kw);
        let want = 6.0 * 2.0_f64.sqrt() * (8.0 + 3.0 * PI);
        assert!(rel(area(&ts), want) < 1e-6 && rel(area(&tf), 168.0) < 1e-6, "{} {} vs {want}", area(&ts), area(&tf));
        assert_eq!(missed, [false, true]);
        // Ends a hair above the floor, at 0.002 and 0.0015: (−6, 0.002) (0, 8) (5, 0.0015). Run on
        // to z = 0 the legs end at x = −6·8/7.998 = −48/7.998 and x = 5·8/7.9985 = 40/7.9985; the
        // sheet is 6 times the legs' lengths from (0, 8), the floor 6 times the width between.
        let near = folded(vec![line((-6.0, 0.002), (0.0, 8.0)), line((0.0, 8.0), (5.0, 0.0015))]);
        let (x0, x1) = (48.0 / 7.998, 40.0 / 7.9985);
        let (sheet_area, floor_area) = (6.0 * ((x0 * x0 + 64.0_f64).sqrt() + (x1 * x1 + 64.0_f64).sqrt()), 6.0 * (x0 + x1));
        let (ts, tf, missed) = at_every_side(&near, &wide, kw, TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)));
        assert!(rel(area(&ts), sheet_area) < 1e-6 && rel(area(&tf), floor_area) < 1e-6, "{} {} vs {sheet_area} {floor_area}", area(&ts), area(&tf));
        assert_eq!(missed, [false, false]);
    }

    /// A folded sheet whose far side slopes only a little (#37815): (x, z) = (−10.16, 7.435) (0, 8)
    /// (3.63, 1.66), y = 2…8, over the floor z = 0, x = −27.37…26.12. The near side runs on to z = 0
    /// at x = 3.63 · 8 / 6.34. The far one would meet z = 0 only at x = −10.16 · 8 / 0.565 = −143.9,
    /// past the floor's end, so it is left as it was, which is said: the sheet is 6 times
    /// √(10.16² + 0.565²) and the near side's length from (0, 8), 116.365, and the floor 6 times
    /// 27.37 and the near side's x, 191.703.
    #[test]
    fn a_side_that_would_meet_a_floor_only_past_its_end_is_left_as_it_was() {
        let xz = Plane::new(Vec3::new(0.0, 8.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let sheet = extrude_sheet(&xz, &[vec![line((-10.16, 7.435), (0.0, 8.0)), line((0.0, 8.0), (3.63, 1.66))]], 0.0, 6.0).unwrap();
        let floor = rect(&Plane::XY, -27.37, 2.0, 26.12, 8.0);
        let near = 3.63_f64 * 8.0 / 6.34;
        let sheet_area = 6.0 * ((10.16_f64 * 10.16 + 0.565 * 0.565).sqrt() + (near * near + 64.0).sqrt());
        let floor_area = 6.0 * (27.37 + near);
        assert!((sheet_area - 116.365).abs() < 1e-3 && (floor_area - 191.703).abs() < 1e-3, "{sheet_area} {floor_area}");
        let (ks, kf) = (TrimKeep::Side(Vec3::new(0.0, 5.0, 8.0)), TrimKeep::Side(Vec3::new(2.29, 5.0, 0.0)));
        let (ts, tf, missed) = at_every_side(&sheet, &floor, ks, kf);
        assert!(rel(area(&ts), sheet_area) < 1e-6 && rel(area(&tf), floor_area) < 1e-6, "{} {} vs {sheet_area} {floor_area}", area(&ts), area(&tf));
        assert_eq!(missed, [true, false]);
        let (tf, ts, missed) = at_every_side(&floor, &sheet, kf, ks);
        assert!(rel(area(&ts), sheet_area) < 1e-6 && rel(area(&tf), floor_area) < 1e-6, "{} {} vs {sheet_area} {floor_area}", area(&ts), area(&tf));
        assert_eq!(missed, [false, true]);
    }

    /// Folded sheets over the floor z = 0, y = 2…8, whose far side can be extended to it, but not
    /// trimmed with it (#37815). The near side is then extended alone, and the far one is said to be
    /// left as it was. Each side of a sheet runs down from (0, 8) in (x, z).
    ///
    /// - (−4.167, 1.442) (0, 8) (4.472, 1.03), over a floor that is 20 wide up to x = 0.0248 and
    ///   6 wide from there on. The near side meets z = 0 at x = 4.472 · 8 / 6.97. The far one would
    ///   meet it inside the wide part, and can't part it there. The sheet is 6 times
    ///   √(4.167² + 6.558²) and the near side's length, 103.650; the floor is 20 · 27.2478 and 6
    ///   times the near side's x less 0.0248, 575.604.
    /// - (−4.288, 1.71) (0, 8) (4.537, 2.548), over a floor that ends 0.01 short of where the near
    ///   side meets z = 0, x = −4.288 · 8 / 6.29. The floor has to be extended to it, which it can't
    ///   be with the far side touching it. The sheet is 6 times the near side's length and
    ///   √(4.537² + 5.452²), 100.650; the floor is 6 times 31.265 and the near side's x, 220.312.
    #[test]
    fn a_far_side_that_keeps_the_trim_from_building_is_left_as_it_was() {
        let xz = Plane::new(Vec3::new(0.0, 8.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let folded = |a: (f64, f64), b: (f64, f64)| extrude_sheet(&xz, &[vec![line(a, (0.0, 8.0)), line((0.0, 8.0), b)]], 0.0, 6.0).unwrap();
        let length = |x: f64, z: f64| (x * x + z * z).sqrt();
        let corners = [(-27.223, -5.0), (0.0248, -5.0), (0.0248, 2.0), (31.58, 2.0), (31.58, 8.0), (0.0248, 8.0), (0.0248, 15.0), (-27.223, 15.0)]
            .map(|(x, y)| Vec2::new(x, y));
        let wide = patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap();
        let short = rect(&Plane::XY, -5.443_736, 2.0, 31.265, 8.0);
        let (right, left) = (4.472_f64 * 8.0 / 6.97, 4.288_f64 * 8.0 / 6.29);
        let cases = [
            (
                folded((-4.167, 1.442), (4.472, 1.03)),
                wide,
                2.566,
                [6.0 * (length(4.167, 6.558) + length(right, 8.0)), 20.0 * 27.2478 + 6.0 * (right - 0.0248)],
                [103.650, 575.604],
            ),
            (
                folded((-4.288, 1.71), (4.537, 2.548)),
                short,
                3.329,
                [6.0 * (length(left, 8.0) + length(4.537, 5.452)), 6.0 * (31.265 + left)],
                [100.650, 220.312],
            ),
        ];
        for (sheet, floor, x, want, rounded) in cases {
            assert!(want.iter().zip(rounded).all(|(w, r)| (w - r).abs() < 1e-3), "{want:?} vs {rounded:?}");
            let (ks, kf) = (TrimKeep::Side(Vec3::new(0.0, 5.0, 8.0)), TrimKeep::Side(Vec3::new(x, 5.0, 0.0)));
            let (ts, tf, missed) = at_every_side(&sheet, &floor, ks, kf);
            assert!(rel(area(&ts), want[0]) < 1e-6 && rel(area(&tf), want[1]) < 1e-6, "{} {} vs {want:?}", area(&ts), area(&tf));
            assert_eq!(missed, [true, false]);
            let (tf, ts, missed) = at_every_side(&floor, &sheet, kf, ks);
            assert!(rel(area(&ts), want[0]) < 1e-6 && rel(area(&tf), want[1]) < 1e-6, "{} {} vs {want:?}", area(&ts), area(&tf));
            assert_eq!(missed, [false, true]);
        }
    }

    /// A folded sheet, (x, z) = (−6, 2) (0, 8) (8, 4), y = 2…8, over a sheet of three faces, a floor
    /// z = 0 from x = −4 to 20, a wall up to z = 9.5 there and a ceiling back to x = 2. The left end is
    /// the nearest side: √8 from the floor's end, against 4 from the right end down to the floor and
    /// 3.5 from the middle of the right leg's sides up to the ceiling. It runs on to z = 0 at x = −8,
    /// 4 past the floor's end. Surface Extend takes it there, 6 · (8√2 + √(8² + 4²)), but beside the
    /// floor it has nothing to trim by: it is left as it was, which is said, and the right end alone
    /// goes down to (16, 0). The folded sheet is then 6 · (6√2 + √(16² + 8²)), and the floor keeps
    /// x = −4…16, 120. With the nearest side only, the trim is refused.
    #[test]
    fn a_nearest_side_that_only_passes_beside_a_sheet_is_left_and_the_other_end_extended() {
        let xz = Plane::new(Vec3::new(0.0, 8.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let over = |chain: &[(f64, f64)]| {
            let lines = chain.windows(2).map(|p| Seg2::Line { a: Vec2::new(p[0].0, p[0].1), b: Vec2::new(p[1].0, p[1].1) }).collect();
            extrude_sheet(&xz, &[lines], 0.0, 6.0).unwrap()
        };
        let folded = over(&[(-6.0, 2.0), (0.0, 8.0), (8.0, 4.0)]);
        let room = over(&[(-4.0, 0.0), (20.0, 0.0), (20.0, 9.5), (2.0, 9.5)]);
        assert_eq!((folded.face_count(), room.face_count()), (2, 3));
        let (diagonal, leg) = (2.0_f64.sqrt(), 5.0_f64.sqrt());

        let past = crate::extend_surface(&folded, &[Vec3::new(-6.0, 5.0, 2.0)], &natural(ExtendLimit::UpToBody(&room))).unwrap();
        assert!(rel(area(&past), 6.0 * (8.0 * diagonal + 4.0 * leg)) < 1e-6, "{}", area(&past));

        let (kf, kr) = (TrimKeep::Side(Vec3::new(0.0, 5.0, 8.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)));
        let want = 6.0 * (6.0 * diagonal + 8.0 * leg);
        let (tf, tr, missed) = at_every_side(&folded, &room, kf, kr);
        assert!(rel(area(&tf), want) < 1e-6 && rel(area(&tr), 120.0) < 1e-6, "{} {} vs {want} 120", area(&tf), area(&tr));
        assert_eq!(missed, [true, false]);
        let (tr, tf, missed) = at_every_side(&room, &folded, kr, kf);
        assert!(rel(area(&tf), want) < 1e-6 && rel(area(&tr), 120.0) < 1e-6, "{} {} vs {want} 120", area(&tf), area(&tr));
        assert_eq!(missed, [false, true]);

        // Told as the side let go, with the one extended instead, and nothing else.
        let (_, _, further) = mutual_trim_noted(&folded, &room, kf, kr, true, ShortSides::Every).unwrap();
        let [left, right] = further.as_slice() else { panic!("{further:?}") };
        assert!(
            (left.at.unwrap() - Vec3::new(-6.0, 5.0, 2.0)).len() < 1e-9 && (right.at.unwrap() - Vec3::new(8.0, 5.0, 4.0)).len() < 1e-9,
            "{further:?}"
        );
        assert!(left.nearest_let_go && left.note().unwrap().contains("never meets the body") && right.left_short.is_none(), "{further:?}");

        let e = mutual_trim_noted(&folded, &room, kf, kr, true, ShortSides::Nearest).unwrap_err();
        assert!(e.to_string().contains("never meets the body"), "{e}");
    }

    /// Where every end would only pass beside the other sheet, the trim is refused in either order. The
    /// folded sheet (x, z) = (−6, 2) (0, 8) (5, 2.5), y = 2…8, stands over a sheet (−4, 0) (0, −1) (4, 0).
    /// Its right end is the nearest: 2.69 from (4, 0), against √8 from (−4, 0) at the left. Run on, the
    /// right leg z = 8 − 1.1x comes to the right face's plane z = (x − 4)/4 at x = 20/3, and the left leg
    /// z = x + 8 to the left one's z = −(x + 4)/4 at x = −7.2, both past the sheet's ends at x = ±4.
    #[test]
    fn a_folded_sheet_with_both_ends_beside_the_other_is_refused() {
        let xz = Plane::new(Vec3::new(0.0, 8.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let over = |chain: &[(f64, f64)]| {
            let lines = chain.windows(2).map(|p| Seg2::Line { a: Vec2::new(p[0].0, p[0].1), b: Vec2::new(p[1].0, p[1].1) }).collect();
            extrude_sheet(&xz, &[lines], 0.0, 6.0).unwrap()
        };
        let folded = over(&[(-6.0, 2.0), (0.0, 8.0), (5.0, 2.5)]);
        let bowl = over(&[(-4.0, 0.0), (0.0, -1.0), (4.0, 0.0)]);
        let (kf, kb) = (TrimKeep::Side(Vec3::new(0.0, 5.0, 8.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, -1.0)));
        for sides in [ShortSides::Every, ShortSides::Nearest] {
            for (a, b, ka, kb) in [(&folded, &bowl, kf, kb), (&bowl, &folded, kb, kf)] {
                let e = mutual_trim_noted(a, b, ka, kb, true, sides).unwrap_err();
                assert!(e.to_string().contains("never meets the body"), "{sides:?}: {e}");
            }
        }
    }

    /// A further end extended together with one that does come down on the other sheet keeps the shape
    /// it has had since #37839, also where it ends beside the sheet: the face under the one end,
    /// continued, stops both. The folded sheet (x, z) = (−5, 3) (0, 8) (8, 1), y = 2…8, over the floor
    /// z = 0, x = −4…20, of a sheet of three faces: its right end comes down at x = 64/7 and its left one
    /// runs on to x = −8, 4 past the floor's end. The folded sheet is 6 · (8√2 + √((64/7)² + 8²)) and the
    /// floor keeps x = −4…64/7, 6 · 92/7.
    #[test]
    fn a_further_end_extended_with_one_that_meets_a_sheet_keeps_its_shape() {
        let xz = Plane::new(Vec3::new(0.0, 8.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let over = |chain: &[(f64, f64)]| {
            let lines = chain.windows(2).map(|p| Seg2::Line { a: Vec2::new(p[0].0, p[0].1), b: Vec2::new(p[1].0, p[1].1) }).collect();
            extrude_sheet(&xz, &[lines], 0.0, 6.0).unwrap()
        };
        let folded = over(&[(-5.0, 3.0), (0.0, 8.0), (8.0, 1.0)]);
        let room = over(&[(-4.0, 0.0), (20.0, 0.0), (20.0, 9.5), (2.0, 9.5)]);
        let foot = 64.0_f64 / 7.0;
        let want = [6.0 * (8.0 * 2.0_f64.sqrt() + (foot * foot + 64.0).sqrt()), 6.0 * (4.0 + foot)];
        let (kf, kr) = (TrimKeep::Side(Vec3::new(0.0, 5.0, 8.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)));
        let (tf, tr, first) = at_every_side(&folded, &room, kf, kr);
        let (sr, sf, second) = at_every_side(&room, &folded, kr, kf);
        for (tf, tr, missed) in [(tf, tr, first), (sf, sr, second)] {
            assert!(rel(area(&tf), want[0]) < 1e-6 && rel(area(&tr), want[1]) < 1e-6, "{} {} vs {want:?}", area(&tf), area(&tr));
            assert_eq!(missed, [false, false]);
        }
    }

    /// A trim tells the further end it extends a folded sheet at, and extends it at the nearest alone
    /// where that is asked for (#36215, #37815). The sheet (x, z) = (−6, 2) (0, 8) (5, 1.5), y = 2…8,
    /// over the floor z = 0, x = −20…20: its nearer end comes down at x = 80/13, the further one, whose
    /// side is at (−6, 5, 2), at x = −8. With both, the sheet is 6 (8√2 + √((80/13)² + 8²)) and the floor
    /// 6 (8 + 80/13). At the nearest alone the left leg stays √72 long and the floor is cut under the
    /// right one only, 6 (20 + 80/13), and nothing is told. In either order. An end left short is named
    /// in the note: the arc of
    /// [`every_end_of_a_folded_sheet_short_of_a_floor_is_extended`], which ends at (6, 5, 2).
    #[test]
    fn a_trim_tells_the_further_end_of_a_folded_sheet() {
        let xz = Plane::new(Vec3::new(0.0, 8.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let folded = |chain: Vec<Seg2>| extrude_sheet(&xz, &[chain], 0.0, 6.0).unwrap();
        let floor = rect(&Plane::XY, -20.0, 2.0, 20.0, 8.0);
        let (top, under) = (TrimKeep::Side(Vec3::new(0.0, 5.0, 8.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)));
        let sheet = folded(vec![line((-6.0, 2.0), (0.0, 8.0)), line((0.0, 8.0), (5.0, 1.5))]);
        let foot = 80.0_f64 / 13.0;
        let right = (foot * foot + 64.0).sqrt();
        let cases = [(ShortSides::Every, 128.0_f64.sqrt(), 8.0 + foot), (ShortSides::Nearest, 72.0_f64.sqrt(), 20.0 + foot)];
        for (sides, left, wide) in cases {
            let (ts, tf, further) = mutual_trim_noted(&sheet, &floor, top, under, true, sides).unwrap();
            let (sf, ss, also) = mutual_trim_noted(&floor, &sheet, under, top, true, sides).unwrap();
            for (ts, tf, further, name) in [(ts, tf, further, "first"), (ss, sf, also, "second")] {
                let want = [6.0 * (left + right), 6.0 * wide];
                assert!(rel(area(&ts), want[0]) < 1e-6 && rel(area(&tf), want[1]) < 1e-6, "{sides:?}: {} {} vs {want:?}", area(&ts), area(&tf));
                if sides == ShortSides::Nearest {
                    assert!(further.is_empty(), "{further:?}");
                    continue;
                }
                let [side] = further.as_slice() else { panic!("{further:?}") };
                assert_eq!((side.surface, side.there, side.nearest_let_go, side.note()), (name, OtherThere::Uncut, false, None));
                assert!((side.at.unwrap() - Vec3::new(-6.0, 5.0, 2.0)).len() < 1e-9, "{side:?}");
            }
        }
        let arc = Seg2::Arc { center: Vec2::new(3.0, 5.0), radius: 3.0 * 2.0_f64.sqrt(), start: 3.0 * PI / 4.0, sweep: -PI };
        let hooked = folded(vec![line((-7.0, 1.0), (0.0, 8.0)), arc]);
        let (_, _, further) = mutual_trim_noted(&floor, &hooked, under, top, true, ShortSides::Every).unwrap();
        let [side] = further.as_slice() else { panic!("{further:?}") };
        let note = side.note().unwrap();
        let said =
            "the second surface is not extended at every side: its side at (6.000, 5.000, 2.000) heads toward the other too, but is left short: ";
        assert!(note.starts_with(said), "{note}");
    }

    /// Surfaces that end on a wall of several faces, whose faces' planes, extended, cross them:
    /// they touch the wall only on their own edges, so they end on it and are kept whole.
    /// - An L-shaped floor (0, 0) (20, 0) (20, 10) (10, 10) (10, 20) (0, 20) and a wall round its
    ///   inside corner, (20, 10) (10, 10) (10, 20), z = -10…10: floor 300, wall's top 2 × 10 × 10
    ///   = 200, 500 stitched in 3 faces.
    /// - The floor x = 0…10, y = 0…10 ending on the wall (0, 0) (0, 10) (-5, 15), whose slanted
    ///   face touches only its corner: floor 100, wall's top 10 × (10 + 5√2); the same wall
    ///   stopping 3 above the floor, extended down to it.
    /// - The same floor and a wall along two of its edges, (10, 0) (10, 10) (0, 10): 100 / 200.
    #[test]
    fn a_surface_ending_on_a_wall_of_several_faces_is_kept_whole() {
        let top = 10.0 * (10.0 + 5.0 * 2.0_f64.sqrt());
        let square = rect(&Plane::XY, 0.0, 0.0, 10.0, 10.0);
        let corner = [Vec2::ZERO, Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0), Vec2::new(10.0, 10.0), Vec2::new(10.0, 20.0), Vec2::new(0.0, 20.0)];
        let l = patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corner), holes: vec![] }).unwrap();
        let cases = [
            (l, bent([20.0, 10.0], [10.0, 10.0], [10.0, 20.0], -10.0, 10.0), Vec3::new(15.0, 10.0, 5.0), 300.0, 200.0, false),
            (square.clone(), bent([0.0, 0.0], [0.0, 10.0], [-5.0, 15.0], -10.0, 10.0), Vec3::new(0.0, 5.0, 5.0), 100.0, top, false),
            (square.clone(), bent([0.0, 0.0], [0.0, 10.0], [-5.0, 15.0], 3.0, 10.0), Vec3::new(0.0, 5.0, 5.0), 100.0, top, true),
            (square, bent([10.0, 0.0], [10.0, 10.0], [0.0, 10.0], -10.0, 10.0), Vec3::new(10.0, 5.0, 5.0), 100.0, 200.0, false),
        ];
        for (floor, w, kw, want_f, want_w, extend) in cases {
            let (tf, tw) = mutual_trim(&floor, &w, TrimKeep::Side(Vec3::new(5.0, 5.0, 0.0)), TrimKeep::Side(kw), extend).unwrap();
            assert!(rel(area(&tf), want_f) < 1e-9 && rel(area(&tw), want_w) < 1e-6, "{} {} vs {want_f} {want_w}", area(&tf), area(&tw));
            assert_eq!((tf.face_count(), tw.face_count()), (1, 2));
            assert!(measure(&tw).unwrap().bbox.min.z.abs() < 1e-6);
            let sewn = stitch(&[&tf, &tw], 0.0).unwrap();
            assert!(sewn.face_count() == 3 && rel(area(&sewn), want_f + want_w) < 1e-6, "{} {}", sewn.face_count(), area(&sewn));
        }
    }

    /// Curved walls of several faces. A wall of a line and a tangent quarter arc, (0, 0) (0, 10)
    /// then round (5, 10) to (5, 15), z = -10…10, and the floor x = -10…10, y = 0…10: the floor
    /// keeps x > 0, 100; the wall its top half, 10 × (10 + 5π/2), on both faces. The same wall
    /// stopping 3 above the floor, extended: the same. A tube of radius 5 (z = -8…8) through a
    /// floor stitched at x = 7 (x, y = -10…10): the disc 25π or the ring 400 − 25π, the tube's
    /// top 80π. A half-round arch (radius 5 about y, centre z = -1) stitched from two quarters
    /// cuts a floor (x = -10…10, y = -5…5) with its cylinder: the strip under it, 10 × 2√24.
    #[test]
    fn curved_sheets_of_several_faces_trim_each_other() {
        let foot = |z0: f64| {
            let chain = vec![
                Seg2::Arc { center: Vec2::new(5.0, 10.0), radius: 5.0, start: PI / 2.0, sweep: PI / 2.0 },
                Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(0.0, 0.0) },
            ];
            let w = extrude_sheet(&Plane::XY, &[chain], z0, 10.0).unwrap();
            assert_eq!(w.face_count(), 2);
            w
        };
        let floor = rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0);
        let top = 10.0 * (10.0 + 2.5 * PI);
        let (kf, kw) = (TrimKeep::Side(Vec3::new(7.0, 6.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)));
        for (w, extend) in [(foot(-10.0), false), (foot(3.0), true)] {
            let (tf, tw) = mutual_trim(&floor, &w, kf, kw, extend).unwrap();
            assert!(rel(area(&tf), 100.0) < 1e-9 && rel(area(&tw), top) < 1e-6, "{} {} vs {top}", area(&tf), area(&tw));
            assert!(measure(&tw).unwrap().bbox.min.z.abs() < 1e-6 && measure(&tf).unwrap().bbox.min.x.abs() < 1e-9);
            assert_eq!(stitch(&[&tf, &tw], 0.0).unwrap().face_count(), 3);
        }
        let stitched = stitch(&[&rect(&Plane::XY, -10.0, -10.0, 7.0, 10.0), &rect(&Plane::XY, 7.0, -10.0, 10.0, 10.0)], 0.0).unwrap();
        let circle = vec![Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = extrude_sheet(&Plane::XY, &[circle], -8.0, 8.0).unwrap();
        for (at, want) in [(Vec3::ZERO, 25.0 * PI), (Vec3::new(8.0, 8.0, 0.0), 400.0 - 25.0 * PI)] {
            let (tp, tt) = mutual_trim(&stitched, &tube, TrimKeep::Side(at), TrimKeep::Side(Vec3::new(5.0, 0.0, 5.0)), false).unwrap();
            assert!(rel(area(&tp), want) < 1e-6 && rel(area(&tt), 80.0 * PI) < 1e-6, "{} {} vs {want}", area(&tp), area(&tt));
        }
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let quarter = |start: f64| {
            extrude_sheet(&xz, &[vec![Seg2::Arc { center: Vec2::new(0.0, -1.0), radius: 5.0, start, sweep: PI / 2.0 }]], -12.0, 12.0).unwrap()
        };
        let arch = stitch(&[&quarter(0.0), &quarter(PI / 2.0)], 0.0).unwrap();
        assert_eq!(arch.face_count(), 2);
        let top = rect(&Plane::XY, -10.0, -5.0, 10.0, 5.0);
        let (ta, strip) = mutual_trim(&arch, &top, TrimKeep::Side(Vec3::new(0.0, 0.0, 4.0)), TrimKeep::Side(Vec3::ZERO), false).unwrap();
        assert!(rel(area(&strip), 10.0 * 2.0 * 24.0_f64.sqrt()) < 1e-6, "{}", area(&strip));
        assert!(ta.face_count() == 2 && measure(&ta).unwrap().bbox.min.z.abs() < 1e-6);
    }

    #[test]
    fn a_surface_ending_on_a_tool_uses_its_exact_boundary() {
        // The arc spans -1/2 to 1/2 radians, so its exact middle is (5, 0).
        // Sweeping along z leaves a cylindrical sheet tangent to x = 5 at that
        // boundary middle. An odd number of display facets misses angle zero;
        // an even number includes it. Contact must keep the same single face.
        let sheet = extrude_sheet(&Plane::XY, &[vec![Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: -0.5, sweep: 1.0 }]], 0.0, 10.0).unwrap();
        let tool = SplitTool::Plane(Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let kept = cut_by(&sheet, &tool, TrimKeep::Side(Vec3::new(5.0, 0.0, 5.0)), false, "first").unwrap();
        assert_eq!(kept.face_count(), 1);
        assert!(kept.same(&sheet));
    }

    /// A point to keep on the cut is refused in the same words by the whole-sheet trim and by a
    /// mutual trim on either path: a region pick on the line x = 0 where the wall cuts a stitched
    /// floor (cut by the wall's surface), and on the bent wall's cut (cut by the whole sheet).
    #[test]
    fn a_point_to_keep_on_the_cut_is_refused() {
        let on_cut = "invalid input: a point to keep is on the cut between regions: pick a point inside the part to keep";
        let w = bent([0.0, 0.0], [0.0, 10.0], [5.0, 15.0], -10.0, 10.0);
        let floor = rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0);
        let on = [Vec3::new(0.0, 5.0, 0.0)];
        assert_eq!(trim_sheet_keep(&floor, &w, TrimKeep::Regions(&on)).unwrap_err().to_string(), on_cut);
        let side = TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0));
        assert_eq!(mutual_trim(&floor, &w, TrimKeep::Regions(&on), side, false).unwrap_err().to_string(), on_cut);
        assert_eq!(mutual_trim(&stitched_floor(), &wall(), TrimKeep::Regions(&on), side, false).unwrap_err().to_string(), on_cut);
    }

    /// Two legs of a sheet, x = 0 and x = 10 (y, z = 0…10), with nothing joining them, either side
    /// of a wall's plane x = 5 that stands apart from them (z = 20…30): no join of theirs lies on
    /// that plane, so it does not part them. They stop short of the wall, and are refused as that.
    #[test]
    fn faces_either_side_of_a_surface_with_no_join_on_it_are_not_cut() {
        let chain = vec![
            Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(0.0, 0.0) },
            Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
            Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
        ];
        let u = extrude_sheet(&Plane::XY, &[chain], 0.0, 10.0).unwrap();
        let base = face_at(&u, Vec3::new(5.0, 0.0, 5.0));
        let legs = crate::remove_faces(&u, &[base]).unwrap();
        assert_eq!(legs.face_count(), 2);
        let w = rect(&Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap(), 0.0, 20.0, 10.0, 30.0);
        let e = mutual_trim(&legs, &w, TrimKeep::Side(Vec3::new(0.0, 5.0, 5.0)), TrimKeep::Side(Vec3::new(5.0, 5.0, 25.0)), false).unwrap_err();
        assert_eq!(e.to_string(), "invalid input: the first surface does not reach the other one: extend it to meet");
    }

    /// A floor stitched at x = 0.01 (x = -10…0.01 and 0.01…10), cut by the wall x = 0 and kept by
    /// a region pick at (7, 6, 0): the join beside the cut, 0.01 from it, is no cut, so the strip
    /// x = 0…0.01 hangs on to the picked patch. The floor keeps x = 0…10, 100, in two faces.
    #[test]
    fn a_join_beside_the_cut_keeps_its_strip_with_the_region() {
        let floor = stitch(&[&rect(&Plane::XY, -10.0, 0.0, 0.01, 10.0), &rect(&Plane::XY, 0.01, 0.0, 10.0, 10.0)], 0.0).unwrap();
        let pick = [Vec3::new(7.0, 6.0, 0.0)];
        let (tf, tw) = mutual_trim(&floor, &wall(), TrimKeep::Regions(&pick), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)), false).unwrap();
        assert!(tf.face_count() == 2 && rel(area(&tf), 100.0) < 1e-9, "{} faces, {}", tf.face_count(), area(&tf));
        assert!(measure(&tf).unwrap().bbox.min.x.abs() < 1e-9 && rel(area(&tw), 100.0) < 1e-9, "{:?} {}", measure(&tf).unwrap().bbox, area(&tw));
        // The same join lying on the cut (the floor stitched at x = 0) still parts the floor.
        let on = stitch(&[&rect(&Plane::XY, -10.0, 0.0, 0.0, 10.0), &rect(&Plane::XY, 0.0, 0.0, 10.0, 10.0)], 0.0).unwrap();
        let (tf, _) = mutual_trim(&on, &wall(), TrimKeep::Regions(&pick), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)), false).unwrap();
        assert!(tf.face_count() == 1 && rel(area(&tf), 100.0) < 1e-9, "{} faces, {}", tf.face_count(), area(&tf));
    }

    /// Region picks on both sides of the wall keep every piece of the stitched floor: the result is
    /// the split as it is, each face the floor's face it is a piece of, its history the split's
    /// own over `[floor]`, not that history read through itself.
    #[test]
    fn keeping_every_region_keeps_the_splits_own_history() {
        let floor = stitched_floor();
        let w = wall();
        let tool = SplitTool::Face { body: &w, face: 0 };
        let (split, _) = crate::splitface::split_if_crossed(&floor, &[0, 1], &tool).unwrap().unwrap();
        assert_eq!(split.face_count(), 3);
        let both = [Vec3::new(-5.0, 5.0, 0.0), Vec3::new(7.0, 5.0, 0.0)];
        let all = keep_cut(&floor, &split, &tool, TrimKeep::Regions(&both)).unwrap();
        assert_eq!(all.history(), split.history());
        let (tf, _) = mutual_trim(&floor, &w, TrimKeep::Regions(&both), TrimKeep::Side(Vec3::new(0.0, 6.0, 6.0)), false).unwrap();
        assert!(tf.face_count() == 3 && rel(area(&tf), 200.0) < 1e-9, "{} faces, {}", tf.face_count(), area(&tf));
        assert_eq!(tf.history(), split.history());
        for p in [Vec3::new(-5.0, 5.0, 0.0), Vec3::new(2.5, 5.0, 0.0), Vec3::new(7.5, 5.0, 0.0)] {
            assert_eq!(piece_at(&tf, p), face_at(&floor, p), "{p:?}");
        }
    }

    /// A sheet folded along a line on the wall's plane x = 0, (5, 0) (0, 5) (5, 10) swept
    /// z = -2…2, both faces on the x > 0 side, with a patch apart from it on the other side
    /// (x = -5): the fold parts nothing, so the patch beyond changes nothing. The sheet meets the
    /// plane as the folded sheet alone does (it ends on it, along the fold), never as a cut that
    /// would drop the patch.
    #[test]
    fn a_fold_on_the_tool_with_a_patch_beyond_is_no_cut() {
        let chain = vec![
            Seg2::Line { a: Vec2::new(-5.0, 8.0), b: Vec2::new(-5.0, 0.0) },
            Seg2::Line { a: Vec2::new(-5.0, 0.0), b: Vec2::new(5.0, 0.0) },
            Seg2::Line { a: Vec2::new(5.0, 0.0), b: Vec2::new(0.0, 5.0) },
            Seg2::Line { a: Vec2::new(0.0, 5.0), b: Vec2::new(5.0, 10.0) },
        ];
        let s = extrude_sheet(&Plane::XY, &[chain], -2.0, 2.0).unwrap();
        let link = face_at(&s, Vec3::new(0.0, 0.0, 0.0));
        let with_patch = crate::remove_faces(&s, &[link]).unwrap();
        let patch = face_at(&with_patch, Vec3::new(-5.0, 4.0, 0.0));
        let alone = crate::remove_faces(&with_patch, &[patch]).unwrap();
        assert_eq!((with_patch.face_count(), alone.face_count()), (3, 2));
        let w = wall();
        let tool = SplitTool::Face { body: &w, face: 0 };
        let kind = |m: FaceMeet| match m {
            FaceMeet::Split(_) => "split",
            FaceMeet::Ends => "ends",
            FaceMeet::Short => "short",
        };
        for probe in [false, true] {
            let (a, b) = (kind(face_meet(&alone, &tool, probe).unwrap()), kind(face_meet(&with_patch, &tool, probe).unwrap()));
            assert_eq!((a, b), ("ends", "ends"), "probe {probe}");
        }
    }

    /// A floor triangle (0, 0) (4, 1) (1, 4) whose corner (0, 0) lies on a wall stitched from two
    /// patches on x = 0 (y = -10…-5 and -5…10, z = -10…10): it ends on the wall and is kept whole,
    /// 7.5, as against a wall of one face; the wall keeps its top, 20 × 10 = 200, in two faces.
    #[test]
    fn a_surface_whose_corner_lies_on_a_stitched_wall_ends_on_it() {
        let tri =
            patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(4.0, 1.0), Vec2::new(1.0, 4.0)]), holes: vec![] })
                .unwrap();
        let yz = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let w = stitch(&[&rect(&yz, -10.0, -10.0, -5.0, 10.0), &rect(&yz, -5.0, -10.0, 10.0, 10.0)], 0.0).unwrap();
        assert_eq!(w.face_count(), 2);
        let (kf, kw) = (TrimKeep::Side(Vec3::new(2.0, 2.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 5.0)));
        let (tf, tw) = mutual_trim(&tri, &w, kf, kw, false).unwrap();
        assert!(tf.face_count() == 1 && rel(area(&tf), 7.5) < 1e-9, "{}", area(&tf));
        assert!(tw.face_count() == 2 && rel(area(&tw), 200.0) < 1e-9, "{}", area(&tw));
        assert!(measure(&tw).unwrap().bbox.min.z.abs() < 1e-9);
    }

    /// A wall at y = 0 from x = 0 to 10, swept from z = 0 to 50, stops where it first runs into
    /// a body, each body's faces as they are (#16537, Surface Extrude To Next). The areas are
    /// worked out from the shapes: 10 wide, up to the first body's underside.
    #[test]
    fn walls_stop_at_the_first_body_in_their_way() {
        let line = || vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let wall = extrude_sheet(&Plane::XY, &[line()], 0.0, 50.0).unwrap();
        let starts = [Vec3::ZERO];
        let up = Vec3::new(0.0, 0.0, 1.0);
        let top = |b: &Body| b.exact_bounds().unwrap().max.z;
        // A slab across the wall from z = 20 to 22: 10 x 20 is left, ending at z = 20.
        let slab = crate::box_solid(Vec3::new(-1.0, -1.0, 20.0), Vec3::new(11.0, 1.0, 22.0)).unwrap();
        let (kept, met) = stop_at_bodies(&wall, &[&slab], &starts, up).unwrap();
        assert!(met && rel(area(&kept), 200.0) < 1e-9 && (top(&kept) - 20.0).abs() < 1e-9, "{} {}", area(&kept), top(&kept));
        // Each kept face is a piece of the wall's one face.
        let h = kept.history().unwrap();
        assert!(h.faces.iter().all(|f| f.origins == [FaceOrigin::Face { operand: 0, face: 0 }]), "{h:?}");
        // A surface body across it at z = 8 is nearer, whichever body comes first: 10 x 8.
        let sheet = rect(&Plane { origin: Vec3::new(0.0, 0.0, 8.0), ..Plane::XY }, -1.0, -1.0, 11.0, 1.0);
        for bodies in [[&slab, &sheet], [&sheet, &slab]] {
            let (kept, met) = stop_at_bodies(&wall, &bodies, &starts, up).unwrap();
            assert!(met && rel(area(&kept), 80.0) < 1e-9 && (top(&kept) - 8.0).abs() < 1e-9, "{}", area(&kept));
        }
        // Swept the other way, down to z = -50, the slab and the sheet are behind it: a slab
        // from z = -32 to -30 stops it at z = -30, 10 x 30.
        let down = extrude_sheet(&Plane::XY, &[line()], -50.0, 0.0).unwrap();
        let under = crate::box_solid(Vec3::new(-1.0, -1.0, -32.0), Vec3::new(11.0, 1.0, -30.0)).unwrap();
        let (kept, met) = stop_at_bodies(&down, &[&slab, &sheet, &under], &starts, up * -1.0).unwrap();
        assert!(met && rel(area(&kept), 300.0) < 1e-9, "{}", area(&kept));
        // A body out of the way cuts nothing: the walls come back whole.
        let aside = crate::box_solid(Vec3::new(40.0, 40.0, 0.0), Vec3::new(50.0, 50.0, 10.0)).unwrap();
        let (kept, met) = stop_at_bodies(&wall, &[&aside], &starts, up).unwrap();
        assert!(!met && rel(area(&kept), 500.0) < 1e-9);
        // A block over the left half only, from z = 20 to 22, under a sheet across at z = 30:
        // the left half would stop at z = 20, but the piece beside the block also runs on over
        // it up to z = 30. That is refused, never kept.
        let half = crate::box_solid(Vec3::new(-1.0, -1.0, 20.0), Vec3::new(5.0, 1.0, 22.0)).unwrap();
        let high = rect(&Plane { origin: Vec3::new(0.0, 0.0, 30.0), ..Plane::XY }, -1.0, -1.0, 11.0, 1.0);
        let e = stop_at_bodies(&wall, &[&half, &high], &starts, up).unwrap_err().to_string();
        assert!(e.contains("not supported yet"), "{e}");
        // Hostile input is refused, not a crash.
        assert!(stop_at_bodies(&wall, &[&slab], &[], up).is_err());
        assert!(stop_at_bodies(&wall, &[&slab], &starts, Vec3::ZERO).is_err());
        assert!(stop_at_bodies(&wall, &[&slab], &[Vec3::new(f64::NAN, 0.0, 0.0)], up).is_err());
    }

    /// A solid To Next keeps the column up to the first body's underside, each face a piece of
    /// the prism's or the body's, and names the body it ends on (#24796). 10 x 10 x 20 = 2000.
    #[test]
    fn a_solid_to_next_ends_at_the_first_body() {
        let column = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 50.0)).unwrap();
        let aside = crate::box_solid(Vec3::new(40.0, 40.0, 0.0), Vec3::new(50.0, 50.0, 10.0)).unwrap();
        let slab = crate::box_solid(Vec3::new(-1.0, -1.0, 20.0), Vec3::new(11.0, 11.0, 22.0)).unwrap();
        let up = Vec3::new(0.0, 0.0, 1.0);
        let ToNextEnd::Stopped { body, hit, inside } = extrude_to_next(&column, &[&aside, &slab], up).unwrap() else { panic!("not stopped") };
        assert!(hit == [1] && !inside, "{hit:?}");
        let v = measure(&body).unwrap().volume;
        assert!(rel(v, 2000.0) < 1e-9, "{v}");
        let h = body.history().unwrap();
        assert_eq!(h.faces.len(), 6);
        let on_slab = h.faces.iter().filter(|f| matches!(f.origins.as_slice(), [FaceOrigin::Face { operand: 2, .. }])).count();
        assert_eq!(on_slab, 1, "{h:?}");
        // Nothing in the way: no body; a direction of no length: refused.
        assert!(matches!(extrude_to_next(&column, &[&aside], up).unwrap(), ToNextEnd::NoBody));
        assert!(extrude_to_next(&column, &[&slab], Vec3::ZERO).is_err());
    }

    /// A wall 2 thick from the line x = 0..20 along (0.6, 0.8, 0), drafted by `degrees` about the
    /// middle of that line: s along the travel from there it is 2 (1 + s tan) thick. Up to a slab
    /// at y = 10 its middle section is a parallelogram of 20 x 10 whose centroid lies at s = 5 / 0.8
    /// = 6.25, so it holds 400 (1 + 6.25 tan). At -2 degrees the sides meet at s = 28.6: the wall
    /// run on by 20 ends in its far cap, by 28.6 in part of it and an edge, by 60 in the edge alone.
    /// A second slab behind the first adds nothing.
    #[test]
    fn a_drafted_wall_to_next_ends_at_the_first_body_however_far_it_would_run() {
        let line = [Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0)];
        let wall = cad_geom::plane_geom::DirectedWall::new(line, Vec3::new(3.0, 4.0, 0.0), false).unwrap();
        let (_, pull) = wall.draft_section().draft_plane(&wall.plane, None).unwrap();
        let slab = |y: f64| crate::box_solid(Vec3::new(-20.0, y, -5.0), Vec3::new(60.0, y + 2.0, 5.0)).unwrap();
        let (near, behind) = (slab(10.0), slab(13.0));
        for (degrees, travel, ends) in
            [(2.0_f64, 60.0, [1, 0]), (-2.0, 20.0, [1, 0]), (-2.0, 28.6, [1, 1]), (-2.0, 60.0, [0, 1]), (0.0, 60.0, [1, 0])]
        {
            let angle = degrees.to_radians();
            let lean = (angle != 0.0).then_some((pull, angle));
            let (prism, faces, end) = wall_to_next(&wall, travel, 2.0, lean, &[&near, &behind]).unwrap();
            let far = faces.iter().filter(|f| **f == WallFace::Far).count();
            let sides = |f: &u32| matches!(faces[*f as usize], WallFace::Below | WallFace::Above);
            let tips = prism.record().edges.iter().filter(|e| e.uses.iter().all(|u| sides(&u.face))).count();
            assert_eq!([far, tips], ends, "{degrees} {travel}");
            let ToNextEnd::Stopped { body, hit, inside } = end else { panic!("{degrees} {travel}: not stopped: {end:?}") };
            assert!(hit == [0] && !inside, "{degrees} {travel}: {hit:?}");
            let volume = measure(&body).unwrap().volume;
            let expected = 400.0 * (1.0 + 6.25 * angle.det_tan());
            assert!(rel(volume, expected) < 1e-9, "{degrees} {travel}: {volume}, not {expected}");
        }
    }

    /// The same wall drafted by -2 degrees closes at y = 27.7 at the latest and never reaches a slab
    /// at y = 40, whether that slab is alone or a body beside the wall's start cuts into it. The line
    /// it starts from runs from s = -6 to 6, so at 12 degrees either way half its thickness,
    /// 1 + s tan 12, is below nothing at one end of that line: refused, not built from the rest.
    #[test]
    fn a_drafted_wall_that_closes_before_a_body_or_at_its_start_is_no_wall_to_next() {
        let line = [Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0)];
        let wall = cad_geom::plane_geom::DirectedWall::new(line, Vec3::new(3.0, 4.0, 0.0), false).unwrap();
        let (_, pull) = wall.draft_section().draft_plane(&wall.plane, None).unwrap();
        let slab = |y: f64| crate::box_solid(Vec3::new(-20.0, y, -5.0), Vec3::new(80.0, y + 2.0, 5.0)).unwrap();
        let beyond = slab(40.0);
        let beside = crate::box_solid(Vec3::new(-20.0, 1.0, -0.1), Vec3::new(3.0, 3.0, 0.1)).unwrap();
        let lean = |degrees: f64| Some((pull, degrees.to_radians()));
        let (_, _, end) = wall_to_next(&wall, 60.0, 2.0, lean(-2.0), &[&beyond]).unwrap();
        assert!(matches!(end, ToNextEnd::NoBody | ToNextEnd::Missed { .. }), "{end:?}");
        let (_, _, end) = wall_to_next(&wall, 60.0, 2.0, lean(-2.0), &[&beyond, &beside]).unwrap();
        assert!(matches!(end, ToNextEnd::Missed { .. }), "{end:?}");
        for degrees in [12.0, -12.0] {
            let e = wall_to_next(&wall, 60.0, 2.0, lean(degrees), &[&slab(10.0)]).unwrap_err();
            assert!(e.to_string().contains("closes the wall"), "{degrees}: {e}");
        }
    }

    /// The wall works out its planes and its neutral plane itself, exactly as its caller did before:
    /// the same wall, faces and end, to the last bit. Without a draft, with the pull a rib has by
    /// itself and with a picked one, along a slanted travel either way, and with sides that meet
    /// before the far end.
    #[test]
    fn a_wall_to_next_is_the_one_its_callers_planes_gave() {
        let line = [Vec3::new(1.0, 0.5, 0.25), Vec3::new(20.0, 3.0, 0.75)];
        let slab = |y: f64| crate::box_solid(Vec3::new(-40.0, y, -9.0), Vec3::new(80.0, y + 2.0, 9.0)).unwrap();
        let (above, below) = (slab(17.0), slab(-15.0));
        let picked = Some(Vec3::new(0.1, 1.0, 0.2));
        let mut ends = Vec::new();
        for flip in [false, true] {
            let wall = DirectedWall::new(line, Vec3::new(3.0, 4.0, 0.5), flip).unwrap();
            for (pull, degrees, travel) in [(None, 0.0_f64, 60.0), (None, 1.5, 60.0), (None, -2.0, 60.0), (picked, 1.5, 60.0), (picked, -1.5, 35.0)] {
                let angle = degrees.to_radians();
                let (neutral, pull) = wall.draft_section().draft_plane(&wall.plane, pull).unwrap();
                let bodies = [&above, &below];
                let before = {
                    let made = wall_between(&wall.planes(travel, 2.0), (angle != 0.0).then_some((&neutral, pull, angle))).unwrap();
                    let end = with_ends(&made.body, &made.ends, &bodies, wall.planes(travel, 2.0).along).unwrap();
                    (made.body, made.faces, end)
                };
                let after = wall_to_next(&wall, travel, 2.0, (angle != 0.0).then_some((pull, angle)), &bodies).unwrap();
                let what = format!("{flip} {degrees} {travel}");
                assert_eq!((before.0.record(), &before.1), (after.0.record(), &after.1), "{what}");
                let (ToNextEnd::Stopped { body: b, hit: bh, inside: bi }, ToNextEnd::Stopped { body: a, hit: ah, inside: ai }) = (before.2, after.2)
                else {
                    panic!("{what}: not stopped")
                };
                assert_eq!((b.record(), b.history(), bh, bi), (a.record(), a.history(), ah, ai), "{what}");
                ends.push(after.1.contains(&WallFace::Far));
            }
        }
        assert!(ends.contains(&true) && ends.contains(&false), "sides that meet before the far end are among them: {ends:?}");
    }

    /// The normal of each face of `b`, from its display triangles' winding (each face is flat).
    fn normals(b: &Body) -> Vec<Vec3> {
        b.faces(0.01).unwrap().iter().map(|f| f.plane_normal.unwrap()).collect()
    }

    /// A wall (the line y = 0 from x = 0 to 10, swept 10 up z) turned over with Reverse Normal
    /// trims at x = 5 as the wall does, keeping half its 100 (#13640), and the half kept faces as
    /// the turned wall did. Its normal is ±y, the other way from the wall's.
    #[test]
    fn a_turned_wall_trims_and_keeps_its_side() {
        let wall = extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }]], 0.0, 10.0).unwrap();
        let turned = crate::reverse_faces(&wall, &[]).unwrap();
        let [n] = normals(&turned)[..] else { panic!("one face") };
        let [m] = normals(&wall)[..] else { panic!("one face") };
        assert!(n.dot(m) < -1.0 + 1e-9 && n.y.abs() > 1.0 - 1e-9, "{n:?} vs {m:?}");
        let cut = SplitTool::Plane(Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let half = trim(&turned, &cut, Vec3::new(1.0, 0.0, 5.0)).unwrap();
        assert!(rel(area(&half), 50.0) < 1e-9, "{}", area(&half));
        assert!(normals(&half).iter().all(|k| k.dot(n) > 1.0 - 1e-9), "{:?} vs {n:?}", normals(&half));
        assert!(measure(&half).unwrap().bbox.max.x < 5.0 + 1e-9);
    }

    // #32917: a B-spline tool face that ends inside what it cuts is continued straight (Ruled)
    // past those edges. Fixtures in closed form:
    // - F1: the cubic z = 30t(1 − t)(1 − 2t), x = 100t (Bézier x 0, 100/3, 200/3, 100; z 0, 10,
    //   −10, 0) extruded along y: one B-spline face. At x = 25 (t = 1/4), z = 2.8125.
    // - W: the wall x = 25, y −10…130, z −30…30, a plane.

    /// F1 over y `y0…y1`: the profile drawn on the plane through the origin along x and z,
    /// extruded along that plane's normal, which is −y; the bounds are checked.
    fn f1(y0: f64, y1: f64) -> Body {
        let xz = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let cubic = vec![Seg2::Cubic {
            p0: Vec2::new(0.0, 0.0),
            p1: Vec2::new(100.0 / 3.0, 10.0),
            p2: Vec2::new(200.0 / 3.0, -10.0),
            p3: Vec2::new(100.0, 0.0),
        }];
        let s = extrude_sheet(&xz, &[cubic], -y1, -y0).unwrap();
        let bb = measure(&s).unwrap().bbox;
        assert!((bb.min.y - y0).abs() < 1e-9 && (bb.max.y - y1).abs() < 1e-9, "{bb:?}");
        assert_eq!(s.face_count(), 1);
        s
    }

    /// The plane x = `x` as a sheet over y `y0…y1`, z `z0…z1`.
    fn wall_at(x: f64, y0: f64, y1: f64, z0: f64, z1: f64) -> Body {
        let yz = Plane::new(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        rect(&yz, y0, z0, y1, z1)
    }

    /// A bilinear B-spline sheet through four corners (`[u0v0, u1v0, u0v1, u1v1]`).
    fn bilinear(c: [[f64; 3]; 4]) -> Body {
        let points: Vec<Vec3> = c.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([1, 1], knots, &points, &[1.0; 4]).unwrap()).unwrap()
    }

    /// Mutual trim of F1 (y 0…120, keeping x < 25) and W (keeping below the sheet).
    fn f1_and_wall(sheet: &Body, wall: &Body) -> Result<(Body, Body)> {
        mutual_trim(sheet, wall, TrimKeep::Side(Vec3::new(10.0, 60.0, 0.0)), TrimKeep::Side(Vec3::new(25.0, 60.0, -20.0)), false)
    }

    /// Matrix 1a: F1 (y 0…120) is short of W (y −10…130). Cutting W, F1 runs on straight past
    /// y = 0 and y = 120; its rows along y are straight, so its continuation is the extrusion
    /// itself, and W keeps 140 × (2.8125 + 30) = 4593.75 below it. F1 is cut by W's plane as
    /// before: its kept piece equals the same trim with W shortened to y 10…110, which built
    /// before this change, and it ends at x = 25.
    #[test]
    fn a_spline_sheet_short_of_a_wall_is_continued_to_cut_it() {
        let sheet = f1(0.0, 120.0);
        let (ts, tw) = f1_and_wall(&sheet, &wall_at(25.0, -10.0, 130.0, -30.0, 30.0)).unwrap();
        assert!(rel(area(&tw), 4593.75) < 1e-6, "{}", area(&tw));
        let bb = measure(&tw).unwrap().bbox;
        assert!((bb.min.y + 10.0).abs() < 1e-9 && (bb.max.y - 130.0).abs() < 1e-9 && (bb.max.z - 2.8125).abs() < 1e-6, "{bb:?}");
        let (contrast, _) = f1_and_wall(&sheet, &wall_at(25.0, 10.0, 110.0, -30.0, 30.0)).unwrap();
        assert!(rel(area(&ts), area(&contrast)) < 1e-9, "{} vs {}", area(&ts), area(&contrast));
        assert!((measure(&ts).unwrap().bbox.max.x - 25.0).abs() < 1e-6);
    }

    /// Matrix 1b: F2, z = f(x) + g(y) with f F1's profile and g(y) = 60v(1 − v) at y = 120v (a
    /// bicubic-by-quadratic net), so its rows across y = 0 and y = 120 leave at slopes ±0.5: its
    /// Ruled continuation is z = f(x) + 0.5y below y = 0 and z = f(x) − 0.5(y − 120) past y = 120
    /// (Natural would carry on the parabola). W keeps 4593.75 + ∫g − 25 − 25 = 5743.75 below it
    /// (∫ g dy over y 0…120 = 1200).
    #[test]
    fn a_curved_side_runs_on_along_its_tangent() {
        let fx = [0.0, 10.0, -10.0, 0.0];
        let gy = [0.0, 30.0, 0.0];
        let mut points = Vec::new();
        for (j, g) in gy.iter().enumerate() {
            for (i, f) in fx.iter().enumerate() {
                points.push(Vec3::new(100.0 * i as f64 / 3.0, 60.0 * j as f64, f + g));
            }
        }
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
        let sheet = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([3, 2], knots, &points, &[1.0; 12]).unwrap()).unwrap();
        let (_, tw) = f1_and_wall(&sheet, &wall_at(25.0, -10.0, 130.0, -30.0, 30.0)).unwrap();
        assert!(rel(area(&tw), 5743.75) < 1e-6, "{}", area(&tw));
    }

    /// Matrix 2: a B-spline wall (a flat bilinear net on x = 25) cut by F1, short of it, keeps
    /// the plane wall's 4593.75: a flat net continued Ruled stays in its plane.
    #[test]
    fn a_spline_sheet_short_of_a_spline_wall_is_continued_to_cut_it() {
        let wall = bilinear([[25.0, -10.0, -30.0], [25.0, 130.0, -30.0], [25.0, -10.0, 30.0], [25.0, 130.0, 30.0]]);
        let (_, tw) = f1_and_wall(&f1(0.0, 120.0), &wall).unwrap();
        assert!(rel(area(&tw), 4593.75) < 1e-6, "{}", area(&tw));
    }

    /// Matrix 3: both short. A (flat net z = 0, x 0…100, y 0…100) and B (flat net x = 50, y
    /// 20…120, z −30…30) each end inside the other: A is continued past y = 100 to cut B, B past
    /// y = 20 to cut A. A keeps x < 50, 5000; B keeps z < 0, 3000.
    #[test]
    fn two_spline_sheets_that_both_end_inside_the_other_trim_each_other() {
        let a = bilinear([[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [0.0, 100.0, 0.0], [100.0, 100.0, 0.0]]);
        let b = bilinear([[50.0, 20.0, -30.0], [50.0, 120.0, -30.0], [50.0, 20.0, 30.0], [50.0, 120.0, 30.0]]);
        let (ta, tb) = mutual_trim(&a, &b, TrimKeep::Side(Vec3::new(10.0, 50.0, 0.0)), TrimKeep::Side(Vec3::new(50.0, 50.0, -10.0)), false).unwrap();
        assert!(rel(area(&ta), 5000.0) < 1e-6 && rel(area(&tb), 3000.0) < 1e-6, "{} {}", area(&ta), area(&tb));
    }

    /// Matrix 3b, the one ordering rule (grow the short one first, then cut the other by it as
    /// grown): B (flat net x = 50, y −10…130, z 5…40) stands above A (flat net z = 0, x 0…100,
    /// y 0…120) without touching it. With `extend`, B grows down to A (to z = 0, 140 × 40 =
    /// 5600), and A is cut by B as grown, keeping x < 50: 50 × 120 = 6000.
    #[test]
    fn the_short_sheet_grows_first_and_cuts_the_other_as_grown() {
        let a = bilinear([[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [0.0, 120.0, 0.0], [100.0, 120.0, 0.0]]);
        let b = bilinear([[50.0, -10.0, 5.0], [50.0, 130.0, 5.0], [50.0, -10.0, 40.0], [50.0, 130.0, 40.0]]);
        let (ka, kb) = (TrimKeep::Side(Vec3::new(25.0, 60.0, 0.0)), TrimKeep::Side(Vec3::new(50.0, 60.0, 20.0)));
        let e = mutual_trim(&a, &b, ka, kb, false).unwrap_err().to_string();
        assert!(e.contains("extend"), "{e}");
        let (ta, tb) = mutual_trim(&a, &b, ka, kb, true).unwrap();
        assert!(rel(area(&ta), 6000.0) < 1e-6 && rel(area(&tb), 5600.0) < 1e-6, "{} {}", area(&ta), area(&tb));
    }

    /// Matrix 4: a flat net strip (z = 0, x −20…20, y −5…5) against a whole tube (radius 10
    /// about the y axis, y −50…50). The strip ends inside the tube at y = ±5 and runs on past
    /// it, cutting the tube in halves: the lower keeps 1000π. The strip is cut by the tube,
    /// unbounded along its axis: inside, |x| < 10, 200.
    #[test]
    fn a_spline_strip_inside_a_tube_is_continued_to_halve_it() {
        let strip = bilinear([[-20.0, -5.0, 0.0], [20.0, -5.0, 0.0], [-20.0, 5.0, 0.0], [20.0, 5.0, 0.0]]);
        let xz = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = extrude_sheet(&xz, &[circle], -50.0, 50.0).unwrap();
        let (ts, tt) =
            mutual_trim(&strip, &tube, TrimKeep::Side(Vec3::new(0.0, 0.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 0.0, -10.0)), false).unwrap();
        assert!(rel(area(&tt), 1000.0 * PI) < 1e-6 && rel(area(&ts), 200.0) < 1e-6, "{} {}", area(&tt), area(&ts));
    }

    /// Matrix 7: the tool is its surface, not its trim: F1's face cut back inside its box (an
    /// outline 0.1…0.9 of each parameter, and a square hole in the middle) cuts W as F1 does,
    /// 4593.75.
    #[test]
    fn a_trimmed_spline_tool_cuts_with_its_surface() {
        let points: Vec<Vec3> = [0.0, 120.0]
            .iter()
            .flat_map(|y| [(0.0, 0.0), (100.0 / 3.0, 10.0), (200.0 / 3.0, -10.0), (100.0, 0.0)].map(|(x, z)| Vec3::new(x, *y, z)))
            .collect();
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let net = solidcraft_geom::bspline::NurbsSurface::new([3, 1], knots, &points, &[1.0; 8]).unwrap();
        let outer = vec![[0.1, 0.1], [0.9, 0.1], [0.9, 0.9], [0.1, 0.9]];
        let hole = vec![[0.45, 0.45], [0.45, 0.55], [0.55, 0.55], [0.55, 0.45]];
        let trimmed = crate::nurbs_region_sheet(&net, &[outer, hole]).unwrap();
        let (_, tw) = f1_and_wall(&trimmed, &wall_at(25.0, -10.0, 130.0, -30.0, 30.0)).unwrap();
        assert!(rel(area(&tw), 4593.75) < 1e-6, "{}", area(&tw));
    }

    /// Matrix 8a: F1 split at y = 60 into two faces on one surface cuts W as F1 does: each face's
    /// surface is the whole net, continued.
    #[test]
    fn a_split_spline_sheet_cuts_with_its_one_surface_continued() {
        let half = Plane::new(Vec3::new(0.0, 60.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let sheet = crate::split_faces(&f1(0.0, 120.0), &[0], &SplitTool::Plane(half)).unwrap();
        assert_eq!(sheet.face_count(), 2);
        let (_, tw) = f1_and_wall(&sheet, &wall_at(25.0, -10.0, 130.0, -30.0, 30.0)).unwrap();
        assert!(rel(area(&tw), 4593.75) < 1e-6, "{}", area(&tw));
    }

    /// Matrix 9b: a continuation that folds before it leaves is refused, saying where. A cone
    /// over a parabola: the bottom row (−10, 0, 0), (−10/3, 2, 0), (10/3, 2, 0), (10, 0, 0) and the
    /// top row half of it raised to z = 10, so every ruling runs to (0, 0, 20). Its top edge
    /// ends inside the wall x = 0 (y −10…10, z −5…40) at (0, 0.75, 10); continued up, it folds at
    /// the apex, first on the middle ruling: √(0.75² + 10²) = 10.028 past the edge (the end
    /// ones √(5² + 10²) = 11.180).
    #[test]
    fn a_continuation_that_folds_inside_is_refused_saying_where() {
        let bottom = [(-10.0, 0.0), (-10.0 / 3.0, 2.0), (10.0 / 3.0, 2.0), (10.0, 0.0)];
        let points: Vec<Vec3> =
            bottom.iter().map(|(x, y)| Vec3::new(*x, *y, 0.0)).chain(bottom.iter().map(|(x, y)| Vec3::new(0.5 * x, 0.5 * y, 10.0))).collect();
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let cone = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([3, 1], knots, &points, &[1.0; 8]).unwrap()).unwrap();
        let wall = wall_at(0.0, -10.0, 10.0, -5.0, 40.0);
        let e = trim(&wall, &SplitTool::Face { body: &cone, face: 0 }, Vec3::new(0.0, 5.0, 30.0)).unwrap_err().to_string();
        let at = "can't be continued past that edge: continued straight on, it would fold back on itself ";
        let d: f64 = e.split(at).nth(1).and_then(|rest| rest.split(' ').next()).and_then(|d| d.parse().ok()).unwrap_or(f64::NAN);
        assert!((d - 10.028).abs() < 1e-9, "{e}");
    }

    /// Matrix 10: a huge reach. F1 only 10 long (y 0…10) against W 10 m long (y −5000…5000):
    /// the continuation runs 5 m each way, straight, and W keeps 10000 × 32.8125 = 328125.
    #[test]
    fn a_short_spline_sheet_is_continued_across_a_long_wall() {
        let (_, tw) = f1_and_wall(&f1(0.0, 10.0), &wall_at(25.0, -5000.0, 5000.0, -30.0, 30.0)).unwrap();
        assert!(rel(area(&tw), 328125.0) < 1e-6, "{}", area(&tw));
    }

    /// Matrix 11a/11b: the trimmed F1 and W sew along their shared cut, one run of length 120
    /// (y 0…120), the wall's cut past the sheet's box left free; unsewn, two bodies of the areas
    /// of matrix 1a.
    #[test]
    fn a_continued_cut_stitches_along_the_sheet() {
        let (ts, tw) = f1_and_wall(&f1(0.0, 120.0), &wall_at(25.0, -10.0, 130.0, -30.0, 30.0)).unwrap();
        let joined = stitch(&[&ts, &tw], 1e-5).unwrap();
        assert!(rel(area(&joined), area(&ts) + 4593.75) < 1e-6, "{}", area(&joined));
        assert!(joined.is_surface());
        let shared: f64 = joined
            .record()
            .edges
            .iter()
            .filter(|e| e.uses.len() == 2)
            .filter_map(|e| {
                let c = ExactCurve::read(e.parameters()).ok()?;
                Some((c.point(e.interval[0])? - c.point(e.interval[1])?).len())
            })
            .sum();
        assert!((shared - 120.0).abs() < 1e-5, "{shared}");
    }

    /// The open cone about the z axis from radius `r0` at z = 0 to `r1` at z = `h` (down for a
    /// negative one).
    fn cone(r0: f64, r1: f64, h: f64) -> Body {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let line = Seg2::Line { a: Vec2::new(r0, 0.0), b: Vec2::new(r1, h) };
        crate::revolve_sheet(&xz, &[vec![line]], Vec2::ZERO, Vec2::Y, 0.0, 2.0 * PI).unwrap()
    }

    /// The sheet on x = `x`, y from -`y` to `y`, z from `z0` to `z1`, drawn from its bottom corner
    /// up, or (`down`) from its top corner down: the point inside a piece of it that says which
    /// side the piece is on is another one then.
    fn upright(x: f64, y: f64, z0: f64, z1: f64, down: bool) -> Body {
        let plane = if down {
            Plane::new(Vec3::new(x, y, z1), Vec3::Y * -1.0, Vec3::Z * -1.0).unwrap()
        } else {
            Plane::new(Vec3::new(x, -y, z0), Vec3::Y, Vec3::Z).unwrap()
        };
        rect(&plane, 0.0, 0.0, 2.0 * y, z1 - z0)
    }

    /// The part of a sheet on x = `x` inside a cone of radius `r` at the sheet's foot, `s` narrower
    /// each mm up: its half width at the cone's radius q is √(q² - x²), and q falls from r to x at
    /// the cut's top, so the area is ∫ 2√(q² - x²) dq / s = (r√(r² - x²) - x² arcosh(r/x)) / s.
    fn inside_cone(r: f64, x: f64, s: f64) -> f64 {
        let tip = if x > 0.0 { x * x * (r / x).det_acosh() } else { 0.0 };
        (r * (r * r - x * x).sqrt() - tip) / s
    }

    /// A sheet that reaches past a cone's tip is cut by the cone as far as the tip and keeps the
    /// part its point is on (#38589). Above the tip the side of the cone was turned round: a point
    /// there kept the piece inside, and a sheet whose outer piece was judged at a point there was
    /// left whole, or lost a face that lies there. The cone from radius 20 to 2 over 40 has its
    /// tip at 20 / 0.45 = 44.44; the others reach theirs, end just short of it, or narrow downwards.
    /// In the 45° one the point to keep, 1 from the axis and 1 above the tip, is as near the tip
    /// as any point of the cone.
    #[test]
    fn a_sheet_past_a_cones_tip_keeps_the_part_its_point_is_on() {
        // The cone (radii at the bottom and top, height), the sheet's x and its height range.
        for (name, r0, r1, h, x, z0, z1) in [
            ("past the tip", 20.0, 2.0, 40.0, 1.0, 0.0, 100.0),
            ("from below the cone", 20.0, 2.0, 40.0, 1.0, -50.0, 100.0),
            ("its tip in the sheet", 20.0, 0.0, 40.0, 0.0, 0.0, 100.0),
            ("just short of its tip", 20.0, 0.01, 44.4, 1.0, 0.0, 100.0),
            ("narrowing down", 20.0, 2.0, -40.0, 1.0, 0.0, 100.0),
            ("45 degrees", 20.0, 2.0, 18.0, 1.0, 0.0, 50.0),
            ("nearly a cylinder", 20.0, 19.9, 40.0, 1.0, 0.0, 16000.0),
        ] {
            let tool = cone(r0, r1, h);
            let (up, s) = (h.signum(), (r0 - r1) / h.abs());
            let tip = r0 / s;
            let inner = inside_cone(r0 - s * z0, x, s);
            let on_cone = TrimKeep::Side(Vec3::new(-(r0 + r1) / 2.0, 0.0, h / 2.0));
            for down in [false, true] {
                let (lo, hi) = if up > 0.0 { (z0, z1) } else { (-z1, -z0) };
                let sheet = upright(x, 60.0, lo, hi, down);
                let outer = 120.0 * (z1 - z0) - inner;
                for (y, z, want) in [
                    (0.0, tip - 0.5 * x / s, outer),
                    (0.0, tip + 1.0, outer),
                    (0.0, z1, outer),
                    (30.0, z1, outer),
                    (50.0, 0.0, outer),
                    (0.0, 0.0, inner),
                ] {
                    let at = Vec3::new(x, y, up * z);
                    // On the cut itself: the cone's tip in the sheet.
                    if x + (z - tip).abs() < 1e-9 {
                        continue;
                    }
                    let what = format!("{name}, down {down}, keeping {at:?}");
                    let (cut, _) = mutual_trim(&sheet, &tool, TrimKeep::Side(at), on_cone, false).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert!(rel(area(&cut), want) < 1e-6, "{what}: {} vs {want}", area(&cut));
                    let cut = trim(&sheet, &SplitTool::Face { body: &tool, face: 0 }, at).unwrap_or_else(|e| panic!("{what}, one tool: {e}"));
                    assert!(rel(area(&cut), want) < 1e-6, "{what}, one tool: {} vs {want}", area(&cut));
                }
            }
        }
    }

    /// Next to the cases above, the cone from radius 20 to 2 over 40 (tip at 44.44). A sheet of
    /// two faces, split at z = 60, keeps the face wholly past the tip with the rest outside. One
    /// that ends at z = 40, below the top of the cut (42.22, where the cone's radius is 1), is cut
    /// in two outside, its inner part that of the whole cut less the part above z = 40. One
    /// wholly above the tip isn't reached; extended, its lower edge (y -5 to 5, z = 50) runs down
    /// to the cone's cut, z = 44.44 - √(y² + 1) / 0.45: 55.556 + (5√26 + arsinh 5) / 0.45 more.
    #[test]
    fn a_sheet_split_past_a_cones_tip_short_of_it_or_above_it() {
        let (tool, s) = (cone(20.0, 2.0, 40.0), 0.45);
        let on_cone = TrimKeep::Side(Vec3::new(-11.0, 0.0, 20.0));
        let side = |y: f64, z: f64| TrimKeep::Side(Vec3::new(1.0, y, z));
        let above = Plane::new(Vec3::new(0.0, 0.0, 60.0), Vec3::X, Vec3::Y).unwrap();
        for down in [false, true] {
            let two = crate::split_faces(&upright(1.0, 40.0, 0.0, 100.0, down), &[0], &SplitTool::Plane(above)).unwrap();
            assert_eq!(two.face_count(), 2);
            for (keep, want) in [
                (side(30.0, 10.0), 8000.0 - inside_cone(20.0, 1.0, s)),
                (side(0.0, 90.0), 8000.0 - inside_cone(20.0, 1.0, s)),
                (side(0.0, 10.0), inside_cone(20.0, 1.0, s)),
            ] {
                let (cut, _) = mutual_trim(&two, &tool, keep, on_cone, false).unwrap();
                assert!(rel(area(&cut), want) < 1e-6, "two faces, down {down}: {} vs {want}", area(&cut));
            }
            let (cut, _) = mutual_trim(&upright(1.0, 60.0, -50.0, 40.0, down), &tool, side(50.0, 0.0), on_cone, false).unwrap();
            let want = 120.0 * 90.0 - (inside_cone(42.5, 1.0, s) - inside_cone(2.0, 1.0, s));
            assert!(rel(area(&cut), want) < 1e-6 && cut.face_count() == 2, "below the cut's top, down {down}: {} vs {want}", area(&cut));
            let high = upright(1.0, 5.0, 50.0, 100.0, down);
            let e = mutual_trim(&high, &tool, side(0.0, 90.0), on_cone, false).unwrap_err().to_string();
            assert!(e.contains("does not reach the other one"), "{e}");
            let (grown, _) = mutual_trim(&high, &tool, side(0.0, 90.0), on_cone, true).unwrap();
            let want = 500.0 + 10.0 * (50.0 - 20.0 / s) + (5.0 * 26.0_f64.sqrt() + 5.0_f64.det_asinh()) / s;
            assert!(rel(area(&grown), want) < 1e-6, "above the tip, down {down}: {} vs {want}", area(&grown));
        }
    }

    /// Split Face names a piece by its side of the tool, and designs hold those names: the sheet
    /// x = 1 cut by the cone from radius 20 to 2 over 40 (tip at 44.44) keeps the sides it has
    /// had, `true` outside the tool. Drawn from its top corner, both pieces are named as inside, the
    /// outer one judged at a point past the tip; were that put right, a pick saved on it would find
    /// the inner piece.
    #[test]
    fn split_pieces_past_a_cones_tip_keep_the_sides_designs_name_them_by() {
        let tool = cone(20.0, 2.0, 40.0);
        let tool = SplitTool::Face { body: &tool, face: 0 };
        for (down, outer_named) in [(false, true), (true, false)] {
            let split = crate::split_faces(&upright(1.0, 60.0, -50.0, 100.0, down), &[0], &tool).unwrap();
            let at = |y: f64| split.face_at(Vec3::new(1.0, y, 0.0), 1e-6).unwrap();
            let sides = crate::split_piece_sides(&split, &[at(0.0), at(50.0)], &tool).unwrap().sides;
            assert_eq!((sides[0][0], sides[1][0]), (Some(false), Some(outer_named)), "down {down}");
        }
    }

    /// Mutual Trim says why when the surface that ends inside can't be continued: the cone of
    /// matrix 9b against the wall, refused as stopping short (as before continuing was asked),
    /// with the reason it wasn't continued.
    #[test]
    fn mutual_trim_says_why_the_surface_that_ends_inside_cant_be_continued() {
        let bottom = [(-10.0, 0.0), (-10.0 / 3.0, 2.0), (10.0 / 3.0, 2.0), (10.0, 0.0)];
        let points: Vec<Vec3> =
            bottom.iter().map(|(x, y)| Vec3::new(*x, *y, 0.0)).chain(bottom.iter().map(|(x, y)| Vec3::new(0.5 * x, 0.5 * y, 10.0))).collect();
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let cone = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([3, 1], knots, &points, &[1.0; 8]).unwrap()).unwrap();
        let wall = wall_at(0.0, -10.0, 10.0, -5.0, 40.0);
        let e = mutual_trim(&wall, &cone, TrimKeep::Side(Vec3::new(0.0, 5.0, 30.0)), TrimKeep::Side(Vec3::new(5.0, 1.0, 5.0)), false)
            .unwrap_err()
            .to_string();
        assert!(e.contains("can't be continued past that edge: continued straight on"), "{e}");
    }

    /// Matrix 17: a tool whose cut ends inside at a point where its surface closes is refused
    /// saying so: a flat triangle net in y = 0, its top row collapsed to the apex (5, 0, 10),
    /// which lies inside the wall x = 5 (y −10…10, z −5…40). Its cut there, x = 5 from z = 0 up,
    /// ends at the apex, and past a point there is no edge to continue.
    #[test]
    fn a_tool_that_closes_to_a_point_is_refused_saying_so() {
        let triangle = bilinear([[-10.0, 0.0, 0.0], [10.0, 0.0, 0.0], [5.0, 0.0, 10.0], [5.0, 0.0, 10.0]]);
        let wall = wall_at(5.0, -10.0, 10.0, -5.0, 40.0);
        let e = trim(&wall, &SplitTool::Face { body: &triangle, face: 0 }, Vec3::new(5.0, 5.0, 30.0)).unwrap_err().to_string();
        assert!(e.contains("can't be continued past that edge: the edge closes to a point there"), "{e}");
    }

    // A B-spline tool face that ends exactly on the rim of what it cuts parts it as it is, and is
    // not continued into another part of it (#42540).

    /// The corners of a U: legs x 0…10 and 30…40, y 0…30, on a base x 0…40, y −10…0. 1000 in all.
    const U: [[f64; 2]; 8] = [[0.0, -10.0], [40.0, -10.0], [40.0, 30.0], [30.0, 30.0], [30.0, 0.0], [10.0, 0.0], [10.0, 30.0], [0.0, 30.0]];

    fn ring(corners: &[[f64; 2]]) -> Loop2 {
        Loop2::polygon(&corners.iter().map(|c| Vec2::new(c[0], c[1])).collect::<Vec<_>>())
    }

    /// A wall z −5…5 on the cubic from (`x0`, `y`) to (`x1`, `y`) with its inner points `a` above and
    /// `a` below `y`: symmetric about its middle, so its mean height is `y`, and it leaves each end
    /// rising by 3 `a` / (`x1` − `x0`).
    fn s_wall_of(x0: f64, x1: f64, y: f64, a: f64) -> Body {
        let third = (x1 - x0) / 3.0;
        let cubic = Seg2::Cubic { p0: Vec2::new(x0, y), p1: Vec2::new(x0 + third, y + a), p2: Vec2::new(x1 - third, y - a), p3: Vec2::new(x1, y) };
        extrude_sheet(&Plane::XY, &[vec![cubic]], -5.0, 5.0).unwrap()
    }

    /// [`s_wall_of`] with `a` 1.
    fn s_wall(x0: f64, x1: f64, y: f64) -> Body {
        s_wall_of(x0, x1, y, 1.0)
    }

    /// `sheet` trimmed by `wall`, keeping what is at `at`, picked by its region and, with `side`, also
    /// by its side of the wall: the area kept is `area_kept`, in `faces` faces.
    fn keeps(sheet: &Body, wall: &Body, at: [f64; 2], side: bool, area_kept: f64, faces: usize) {
        let tool = SplitTool::Face { body: wall, face: 0 };
        let at = [Vec3::new(at[0], at[1], 0.0)];
        let picks = [TrimKeep::Regions(&at), TrimKeep::Side(at[0])];
        for keep in picks.into_iter().take(if side { 2 } else { 1 }) {
            let cut = trim_keep(sheet, &tool, keep).unwrap();
            assert!(rel(area(&cut), area_kept) < 1e-6 && cut.face_count() == faces, "{} in {} faces, not {area_kept}", area(&cut), cut.face_count());
        }
    }

    /// The left leg of the U crossed at y = 15 by a wall exactly as wide as it: the leg loses its top,
    /// 10 × 15 = 150, and 850 stay. The same with the wall 0.001 longer at each end. Continued, the
    /// wall would rise by 0.3 to y = 22.5 in the middle of the right leg and take 10 × 7.5 there too.
    #[test]
    fn a_spline_tool_face_ending_on_the_rim_cuts_only_what_it_crosses() {
        let sheet = patch_region(&Plane::XY, &Region2 { outer: ring(&U), holes: vec![] }).unwrap();
        for past in [0.0, 0.001] {
            let wall = s_wall(-past, 10.0 + past, 15.0);
            keeps(&sheet, &wall, [20.0, -5.0], true, 850.0, 1);
            keeps(&sheet, &wall, [5.0, 28.0], true, 150.0, 1);
        }
    }

    /// The same leg with a wall from x = 2 to 8, which ends inside it at both ends, rising by 0.5: it is
    /// still continued both ways, over the left leg from y = 14 to 16 (15 in the mean) and over the right
    /// one from y = 26 at x = 30 to 30 at x = 38. The legs lose 150 and 8 × 2 = 16; 834 stay. The two
    /// pieces above it don't touch: a pick by region keeps the one it is in, by side both.
    #[test]
    fn a_spline_tool_face_ending_inside_is_still_continued() {
        let sheet = patch_region(&Plane::XY, &Region2 { outer: ring(&U), holes: vec![] }).unwrap();
        let wall = s_wall(2.0, 8.0, 15.0);
        keeps(&sheet, &wall, [20.0, -5.0], true, 834.0, 1);
        keeps(&sheet, &wall, [5.0, 28.0], false, 150.0, 1);
        let both = trim(&sheet, &SplitTool::Face { body: &wall, face: 0 }, Vec3::new(5.0, 28.0, 0.0)).unwrap();
        assert!(rel(area(&both), 166.0) < 1e-6 && both.face_count() == 2, "{} in {} faces", area(&both), both.face_count());
    }

    /// Sheets of several faces. The U in five tiles, the left leg one of them, keeps 850 as in one
    /// face. Two tiles x 0…10 and 10…20 (y 0…30) are joined at x = 10, where the wall ends: that edge is
    /// inside the sheet, so the wall is continued across the second tile, at 15 + 0.3 × 5 = 16.5 in the
    /// mean, and 150 + 165 = 315 of the 600 stay below it.
    #[test]
    fn a_spline_tool_face_is_continued_across_an_edge_inside_the_sheet_and_not_past_its_rim() {
        let sewn = |tiles: &[[f64; 4]]| {
            let tiles: Vec<Body> = tiles.iter().map(|t| rect(&Plane::XY, t[0], t[1], t[2], t[3])).collect();
            let sheet = stitch(&tiles.iter().collect::<Vec<_>>(), 0.0).unwrap();
            assert_eq!(sheet.face_count(), tiles.len());
            sheet
        };
        let wall = s_wall(0.0, 10.0, 15.0);
        let u = sewn(&[[0.0, -10.0, 10.0, 0.0], [10.0, -10.0, 30.0, 0.0], [30.0, -10.0, 40.0, 0.0], [0.0, 0.0, 10.0, 30.0], [30.0, 0.0, 40.0, 30.0]]);
        keeps(&u, &wall, [20.0, -5.0], true, 850.0, 5);
        keeps(&u, &wall, [5.0, 28.0], false, 150.0, 1);
        // The right leg in two tiles, the upper one above the level of a nearly flat wall: by region, both
        // hang together with the base.
        let six = sewn(&[
            [0.0, -10.0, 10.0, 0.0],
            [10.0, -10.0, 30.0, 0.0],
            [30.0, -10.0, 40.0, 0.0],
            [0.0, 0.0, 10.0, 30.0],
            [30.0, 0.0, 40.0, 20.0],
            [30.0, 20.0, 40.0, 30.0],
        ]);
        keeps(&six, &s_wall_of(0.0, 10.0, 15.0, 0.01), [20.0, -5.0], false, 850.0, 6);
        let two = sewn(&[[0.0, 0.0, 10.0, 30.0], [10.0, 0.0, 20.0, 30.0]]);
        keeps(&two, &wall, [5.0, 5.0], true, 315.0, 2);
        keeps(&two, &wall, [5.0, 28.0], true, 285.0, 2);
    }

    /// The square x and y 0…40 with holes: 1600 less them.
    fn holed(holes: &[&[[f64; 2]]]) -> Body {
        let outer = ring(&[[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]]);
        patch_region(&Plane::XY, &Region2 { outer, holes: holes.iter().map(|h| ring(h)).collect() }).unwrap()
    }

    /// The corners of the rectangle x `x0`…`x1`, y `y0`…`y1`.
    fn corners(x0: f64, y0: f64, x1: f64, y1: f64) -> [[f64; 2]; 4] {
        [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    /// A flat sheet stitched to the walls of a pocket cuts a wider wall beside the pocket as the flat
    /// sheet alone does (#46226): only its flat faces come to the wall. The square with a hole x
    /// 5…15, y 10…20, four walls 4 deep round the hole and, in turn, no floor, a floor, or a floor
    /// and a strip y 40…44 more of the square's plane, two faces on one surface then; the wall x = 25
    /// runs past it at both ends, y -8…48, z -12…12. Left of the wall the square keeps 25 × 40 - 10 ×
    /// 10 = 900, the walls are 40 × 4 = 160, the floor 100 and the strip 25 × 4 = 100; the wall's top
    /// half is 56 × 12 = 672. Either way round, with `extend` and without. A wall through the pocket,
    /// x = 10, meets the square, two of the pocket's walls and its floor, on no one surface: refused
    /// as before.
    #[test]
    fn a_flat_sheet_with_a_pocket_beside_the_cut_trims_a_wider_wall() {
        let square = holed(&[&corners(5.0, 10.0, 15.0, 20.0)]);
        let at = |x, y| Vec2::new(x, y);
        let round = [at(5.0, 10.0), at(15.0, 10.0), at(15.0, 20.0), at(5.0, 20.0), at(5.0, 10.0)];
        let chain: Vec<Seg2> = round.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
        let walls = extrude_sheet(&Plane::XY, &[chain], -4.0, 0.0).unwrap();
        let low = Plane::new(Vec3::new(0.0, 0.0, -4.0), Vec3::X, Vec3::Y).unwrap();
        let (floor, strip) = (rect(&low, 5.0, 10.0, 15.0, 20.0), rect(&Plane::XY, 0.0, 40.0, 40.0, 44.0));
        let (ks, kw) = (TrimKeep::Side(Vec3::new(2.0, 2.0, 0.0)), TrimKeep::Side(Vec3::new(25.0, 20.0, 6.0)));
        let wide = wall_at(25.0, -8.0, 48.0, -12.0, 12.0);
        for (parts, faces, kept) in [
            (vec![&square], 1, 900.0),
            (vec![&square, &walls], 5, 1060.0),
            (vec![&square, &walls, &floor], 6, 1160.0),
            (vec![&square, &walls, &floor, &strip], 7, 1260.0),
        ] {
            let sheet = if parts.len() == 1 { square.clone() } else { stitch(&parts, 0.0).unwrap() };
            assert_eq!(sheet.face_count(), faces);
            for extend in [false, true] {
                let (ts, tw) = mutual_trim(&sheet, &wide, ks, kw, extend).unwrap();
                let (tw2, ts2) = mutual_trim(&wide, &sheet, kw, ks, extend).unwrap();
                for (ts, tw) in [(&ts, &tw), (&ts2, &tw2)] {
                    assert_eq!((ts.face_count(), tw.face_count()), (faces, 1));
                    assert!(rel(area(ts), kept) < 1e-9 && rel(area(tw), 672.0) < 1e-9, "{faces} {extend}: {} {}", area(ts), area(tw));
                    assert!((measure(ts).unwrap().bbox.max.x - 25.0).abs() < 1e-9 && measure(tw).unwrap().bbox.min.z.abs() < 1e-9);
                    assert_eq!((pieces_of(ts), pieces_of(tw)), ((0..faces).collect(), vec![0]));
                }
            }
        }
        let pocketed = stitch(&[&square, &walls, &floor], 0.0).unwrap();
        // the same wall less its corner y -8…-4, z -12…0: the edge that leaves, y -8…-4 at z = 0, lies
        // in the square's plane, and the top half is the 672 it was
        let yz = Plane::new(Vec3::new(25.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let notched = [[-8.0, 0.0], [-4.0, 0.0], [-4.0, -12.0], [48.0, -12.0], [48.0, 12.0], [-8.0, 12.0]];
        let notched = patch_region(&yz, &Region2 { outer: ring(&notched), holes: vec![] }).unwrap();
        let (ts, tw) = mutual_trim(&pocketed, &notched, ks, kw, false).unwrap();
        assert!(rel(area(&ts), 1160.0) < 1e-9 && rel(area(&tw), 672.0) < 1e-9, "{} {}", area(&ts), area(&tw));
        let through = wall_at(10.0, -8.0, 48.0, -12.0, 12.0);
        let e = mutual_trim(&pocketed, &through, ks, TrimKeep::Side(Vec3::new(10.0, 30.0, 6.0)), false).unwrap_err().to_string();
        assert!(e.contains("meets the second surface only inside it and does not cut it through"), "{e}");
    }

    /// The square with the pocket of [`a_flat_sheet_with_a_pocket_beside_the_cut_trims_a_wider_wall`],
    /// moved 20 to the left (x -20…20, the hole x -15…-5), and a channel open downward over it, y
    /// -8…48: its near leg x = 0 from z = -10 to the roof z = 10, its far leg x = 30, which the square
    /// ends 10 short of. Where the far leg comes down to z = -10 too, the square's plane would take 10 ×
    /// 56 of it where no part of the sheet is: refused. Where it ends at z = 4, above that plane, only
    /// the near leg is cut: the roof 30 × 56, 10 × 56 of the near leg and the far one's 6 × 56 stay,
    /// 2576, and left of the near leg 20 × 40 - 100 + 160 + 100 = 960 of the sheet.
    #[test]
    fn a_stitched_sheet_cuts_no_part_of_a_wider_surface_it_does_not_come_to() {
        let outer = ring(&corners(-20.0, 0.0, 20.0, 40.0));
        let square = patch_region(&Plane::XY, &Region2 { outer, holes: vec![ring(&corners(-15.0, 10.0, -5.0, 20.0))] }).unwrap();
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let round = vec![
            line([-15.0, 10.0], [-5.0, 10.0]),
            line([-5.0, 10.0], [-5.0, 20.0]),
            line([-5.0, 20.0], [-15.0, 20.0]),
            line([-15.0, 20.0], [-15.0, 10.0]),
        ];
        let walls = extrude_sheet(&Plane::XY, &[round], -4.0, 0.0).unwrap();
        let low = Plane::new(Vec3::new(0.0, 0.0, -4.0), Vec3::X, Vec3::Y).unwrap();
        let sheet = stitch(&[&square, &walls, &rect(&low, -15.0, 10.0, -5.0, 20.0)], 0.0).unwrap();
        // Swept along -Y from y = 48.
        let xz = Plane::new(Vec3::new(0.0, 48.0, 0.0), Vec3::X, Vec3::Z).unwrap();
        let channel = |foot: f64| {
            let chain = vec![line([0.0, -10.0], [0.0, 10.0]), line([0.0, 10.0], [30.0, 10.0]), line([30.0, 10.0], [30.0, foot])];
            extrude_sheet(&xz, &[chain], 0.0, 56.0).unwrap()
        };
        let (ks, kc) = (TrimKeep::Side(Vec3::new(-18.0, 2.0, 0.0)), TrimKeep::Side(Vec3::new(15.0, 20.0, 10.0)));
        let long = channel(-10.0);
        assert!(long.face_count() == 3 && rel(area(&long), 70.0 * 56.0) < 1e-9, "{}", area(&long));
        let e = mutual_trim(&sheet, &long, ks, kc, false).unwrap_err().to_string();
        assert!(e.contains("meets the second surface only inside it and does not cut it through"), "{e}");
        let (ts, tc) = mutual_trim(&sheet, &channel(4.0), ks, kc, false).unwrap();
        assert!(rel(area(&ts), 960.0) < 1e-9 && rel(area(&tc), 2576.0) < 1e-9, "{} {}", area(&ts), area(&tc));
    }

    /// A bowl of two faces that only touches the square of 1600: the trough of
    /// [`a_spline_tool_face_that_only_touches_the_sheet_leaves_all_of_it`], x 5…35, so its touch line y
    /// = 20 ends inside the square at both ends, and a slanted wall on from its rim, 10 and more above.
    /// The touch cuts nothing off: refused, not half of the square taken away.
    #[test]
    fn a_sheet_of_two_faces_that_only_touches_a_surface_cuts_nothing_off() {
        let low = -10.0 / 3.0;
        let cubic = Seg2::Cubic { p0: Vec2::new(5.0, 10.0), p1: Vec2::new(15.0, low), p2: Vec2::new(25.0, low), p3: Vec2::new(35.0, 10.0) };
        let on = Seg2::Line { a: Vec2::new(35.0, 10.0), b: Vec2::new(45.0, 15.0) };
        let bowl = extrude_sheet(&Plane::YZ, &[vec![cubic, on]], 5.0, 35.0).unwrap();
        assert_eq!(bowl.face_count(), 2);
        let (ks, kb) = (TrimKeep::Side(Vec3::new(5.0, 5.0, 0.0)), TrimKeep::Side(Vec3::new(20.0, 40.0, 12.5)));
        let e = mutual_trim(&holed(&[]), &bowl, ks, kb, false).unwrap_err().to_string();
        assert!(e.contains("meets the first surface only inside it and does not cut it through"), "{e}");
    }

    /// A wall that ends on the rim where its cut parts nothing is still continued. In the square with a
    /// hole x and y 15…25 (1500), the walls at y = 20 in the mean:
    /// - from the border to the hole, x 0…15: past the hole, at x 25…40, it is at 20 + 0.2 × 17.5 =
    ///   23.5, and 15 × 20 + 10 × 15 + 15 × 23.5 = 802.5 stay below;
    /// - over the hole alone, x 15…25: symmetric about the square's middle, 750;
    /// - from the border over the hole to its far rim, x 0…25: over x 0…15 it bulges by
    ///   25 × 1.5 (0.6 × 0.4)² = 2.16, and past the hole it is at 20 + 0.12 × 7.5 = 20.9: 302.16 + 150 +
    ///   313.5 = 765.66.
    ///
    /// Over the gap of the U alone, x 10…30 at y = 15, it runs on into both legs, at 15 ∓ 0.15 × 5:
    /// 400 + 142.5 + 157.5 = 700.
    #[test]
    fn a_spline_tool_face_ending_on_the_rim_where_it_parts_nothing_is_still_continued() {
        let sheet = holed(&[&corners(15.0, 15.0, 25.0, 25.0)]);
        for (x0, x1, below) in [(0.0, 15.0, 802.5), (15.0, 25.0, 750.0), (0.0, 25.0, 765.66)] {
            let wall = s_wall(x0, x1, 20.0);
            keeps(&sheet, &wall, [5.0, 5.0], true, below, 1);
            keeps(&sheet, &wall, [5.0, 35.0], true, 1500.0 - below, 1);
        }
        let u = patch_region(&Plane::XY, &Region2 { outer: ring(&U), holes: vec![] }).unwrap();
        keeps(&u, &s_wall(10.0, 30.0, 15.0), [20.0, -5.0], true, 700.0, 1);
    }

    /// The U with a hole x 4…6, y 14…16 in its left leg (996), and a wall from that hole to the leg's
    /// inner side, x 6…10 at y = 15, bulging by 0.2: it is continued past the hole, falling by 0.15 a mm,
    /// to the leg's outer side, and not past the inner side into the right leg. Over it lie 4 × 15.6,
    /// 2 × 14 beside the hole and 4 × 15, so 996 − 150.4 = 845.6 stay.
    #[test]
    fn a_spline_tool_face_from_a_hole_to_the_border_is_continued_past_the_hole_only() {
        let sheet = patch_region(&Plane::XY, &Region2 { outer: ring(&U), holes: vec![ring(&corners(4.0, 14.0, 6.0, 16.0))] }).unwrap();
        let wall = s_wall_of(6.0, 10.0, 15.0, 0.2);
        keeps(&sheet, &wall, [20.0, -5.0], true, 845.6, 1);
        keeps(&sheet, &wall, [5.0, 28.0], true, 150.4, 1);
    }

    /// A hole of 250 round a tongue x 15…25 that ends at y = 15: from its rim to its rim at y = 20 the
    /// wall cuts the tongue's end off, 10 × 5, and nothing of the other 1300. Picked by region: the 1300
    /// lie on both sides of the wall, which the pick by its side doesn't tell apart.
    #[test]
    fn a_spline_tool_face_across_a_tongue_in_a_hole_cuts_the_tongue_only() {
        let sheet = holed(&[&[[10.0, 10.0], [30.0, 10.0], [30.0, 30.0], [25.0, 30.0], [25.0, 15.0], [15.0, 15.0], [15.0, 30.0], [10.0, 30.0]]]);
        for past in [0.0, 0.001] {
            let wall = s_wall(15.0 - past, 25.0 + past, 20.0);
            keeps(&sheet, &wall, [20.0, 16.0], false, 50.0, 1);
            for at in [[5.0, 5.0], [5.0, 35.0], [20.0, 35.0]] {
                keeps(&sheet, &wall, at, false, 1300.0, 1);
            }
        }
    }

    /// A trough that only touches the square of 1600, along y = 20: the cubic (y, z) = (5, 10) (15, −10/3)
    /// (25, −10/3) (35, 10) is at 2 × 10/8 − 2 × 3/8 × 10/3 = 0 in its middle, its lowest point. The whole
    /// sheet is on one side of it, so one point keeps both pieces the touch line parts.
    #[test]
    fn a_spline_tool_face_that_only_touches_the_sheet_leaves_all_of_it() {
        let sheet = holed(&[]);
        let low = -10.0 / 3.0;
        let cubic = Seg2::Cubic { p0: Vec2::new(5.0, 10.0), p1: Vec2::new(15.0, low), p2: Vec2::new(25.0, low), p3: Vec2::new(35.0, 10.0) };
        let trough = extrude_sheet(&Plane::YZ, &[vec![cubic]], -5.0, 45.0).unwrap();
        for y in [5.0, 35.0] {
            let kept = trim_keep(&sheet, &SplitTool::Face { body: &trough, face: 0 }, TrimKeep::Side(Vec3::new(5.0, y, 0.0))).unwrap();
            assert!(rel(area(&kept), 1600.0) < 1e-6 && kept.face_count() == 2, "{} in {} faces", area(&kept), kept.face_count());
        }
    }

    /// Walls run out to a face have to be cut whole ([`TrimKeep::CutOff`]). Two upright walls 40 high over
    /// x 0…10 and 30…40, and a spline face over the first alone, at z = 15 in the mean and rising by 0.3 at
    /// its end: it parts the first, and is continued to the second, which it cuts at 15 + 0.3 × 25 = 22.5:
    /// 150 + 225. Without corners to cut off it is not, and the second stays whole: 150 + 400.
    #[test]
    fn a_spline_tool_face_over_one_of_two_walls_is_continued_to_the_other_where_both_have_to_be_cut() {
        let line = |x: f64| vec![Seg2::Line { a: Vec2::new(x, 0.0), b: Vec2::new(x + 10.0, 0.0) }];
        let walls = extrude_sheet(&Plane::XY, &[line(0.0), line(30.0)], 0.0, 40.0).unwrap();
        // (x, y) of the wall over the leg, turned to (x, z)
        let upright = Plane { origin: Vec3::ZERO, x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let cubic =
            Seg2::Cubic { p0: Vec2::new(0.0, 15.0), p1: Vec2::new(10.0 / 3.0, 16.0), p2: Vec2::new(20.0 / 3.0, 14.0), p3: Vec2::new(10.0, 15.0) };
        let lid = extrude_sheet(&upright, &[vec![cubic]], -5.0, 5.0).unwrap();
        let tool = SplitTool::Face { body: &lid, face: 0 };
        let at = [Vec3::ZERO, Vec3::new(30.0, 0.0, 0.0)];
        let off = [0.0, 10.0, 30.0, 40.0].map(|x| Vec3::new(x, 0.0, 40.0));
        let cut = trim_keep(&walls, &tool, TrimKeep::CutOff { at: &at, off: &off }).unwrap();
        assert!(rel(area(&cut), 375.0) < 1e-6, "{}", area(&cut));
        let one = trim_keep(&walls, &tool, TrimKeep::Regions(&at)).unwrap();
        assert!(rel(area(&one), 550.0) < 1e-6, "{}", area(&one));
        // A corner that is no point is refused, and not left out (550).
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let off = [off[0], Vec3::new(bad, 0.0, 40.0)];
            let e = trim_keep(&walls, &tool, TrimKeep::CutOff { at: &at, off: &off }).unwrap_err().to_string();
            assert!(e.contains("a corner to cut off is not finite"), "{e}");
        }
    }

    /// The floor of #36215: z = 0, x −10…10, y 0…10.
    fn floor_36215() -> Body {
        rect(&Plane::XY, -10.0, 0.0, 10.0, 10.0)
    }

    /// An arch along y = 2…8 on the circle of radius 5 about (x, z) = (0, `cz`): one face for
    /// each arc of `arcs` (its start angle from +x toward +z, and its sweep), end to end. Each arc
    /// is extruded alone and the faces sewn, since one extrusion makes arcs of one circle one face.
    fn arch(cz: f64, arcs: &[(f64, f64)]) -> Body {
        // x across, z up; the plane's normal is −y, so −8…−2 along it is y = 8…2.
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let faces: Vec<Body> = arcs
            .iter()
            .map(|(start, sweep)| {
                let arc = vec![Seg2::Arc { center: Vec2::new(0.0, cz), radius: 5.0, start: *start, sweep: *sweep }];
                extrude_sheet(&xz, &[arc], -8.0, -2.0).unwrap()
            })
            .collect();
        let a = match faces.as_slice() {
            [one] => one.clone(),
            many => stitch(&many.iter().collect::<Vec<_>>(), 0.0).unwrap(),
        };
        assert_eq!(a.face_count(), arcs.len());
        a
    }

    /// The floor and the arch trimmed by each other, the floor keeping (0, 5, 0) and the arch
    /// `top`, in either order (`swapped`: the arch first), with `extend`: the floor's piece and
    /// the arch's.
    fn floor_and_arch(arch: &Body, top: Vec3, swapped: bool) -> (Body, Body) {
        let (floor, under) = (floor_36215(), TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)));
        if swapped {
            let (ta, tf) = mutual_trim(arch, &floor, TrimKeep::Side(top), under, true).unwrap();
            (tf, ta)
        } else {
            mutual_trim(&floor, arch, under, TrimKeep::Side(top), true).unwrap()
        }
    }

    /// What the cuts of a trim of several sheets kept is extended at an end of its own (#42906). An
    /// arch of radius 5 about z = 1, from its middle on the right over the top and down through the
    /// floor on the left, of which the right quarter is kept: the whole reaches the floor, the
    /// quarter stops 1 above it. It runs on through asin(1/5) of the circle, 30 asin(1/5) more, to
    /// x = √24, also where the floor ends at 4.5 and is kept there: that part runs on to √24 too.
    /// With that floor kept left of the arch's middle, where it meets the arch already, the quarter
    /// ends the same: on the floor as it would run on. A floor beside the arch (y = 10…20) is not
    /// there to meet, so the quarter is left, and why is told.
    #[test]
    fn a_kept_part_is_extended_at_an_end_of_its_own() {
        let (low, root) = (0.2_f64.det_asin(), 24.0_f64.sqrt());
        let (whole, quarter) = (arch(1.0, &[(0.0, 7.0 / 6.0 * PI)]), arch(1.0, &[(0.0, PI / 2.0)]));
        let floor = |x0: f64, x1: f64| rect(&Plane::XY, x0, 0.0, x1, 10.0);
        let meets = 30.0 * (PI / 2.0 + low);
        for swapped in [false, true] {
            let ends = |part: &Body, sheet: &Body| {
                let (arch, floor) = ([&quarter, &whole, &whole], [part, sheet, sheet]);
                let (mut grown, told) = if swapped { kept_ends_to_meet(floor, arch) } else { kept_ends_to_meet(arch, floor) }.unwrap();
                if swapped {
                    grown.reverse();
                }
                (grown.map(|part| part.map(|(body, of_the_sheet)| (!of_the_sheet).then_some(body).unwrap())), told)
            };
            let ([arch, none], told) = ends(&floor(0.0, root), &floor_36215());
            assert!(rel(area(&arch.unwrap()), meets) < 1e-9 && none.is_none() && told.is_empty(), "{told:?}");
            let ([arch, wider], told) = ends(&floor(0.0, 4.5), &floor(-10.0, 4.5));
            assert!(rel(area(&arch.unwrap()), meets) < 1e-9 && rel(area(&wider.unwrap()), 10.0 * root) < 1e-9 && told.is_empty(), "{told:?}");
            let ([arch, none], told) = ends(&floor(-root, 0.0), &floor(-10.0, 4.5));
            assert!(rel(area(&arch.unwrap()), meets) < 1e-9 && none.is_none() && told.is_empty(), "{told:?}");
            let beside = |x0: f64, x1: f64| rect(&Plane::XY, x0, 10.0, x1, 20.0);
            let (left, told) = ends(&beside(0.0, root), &beside(-10.0, 10.0));
            assert!(left.iter().all(Option::is_none));
            let [side] = told.as_slice() else { panic!("{told:?}") };
            assert_eq!(side.surface, if swapped { "second" } else { "first" });
            assert!(side.at.is_some_and(|p| (p - Vec3::new(5.0, 5.0, 1.0)).len() < 1e-9), "{side:?}");
            assert!(side.left_short.as_ref().is_some_and(|why| why.contains("past the end of the other")), "{side:?}");
        }
    }

    /// A sheet of two faces beside the part is no more there to meet than one of one face: the quarter
    /// arch of [`a_kept_part_is_extended_at_an_end_of_its_own`] and a floor over y = 10…20 that rises
    /// at 45° from x = 10. Surface Extend up to the whole of it stops on the floor's surface,
    /// continued, which is no joint for a trim: the quarter is left as it is, and why is told.
    #[test]
    fn a_kept_part_is_not_extended_beside_a_sheet_of_two_faces() {
        let (whole, quarter) = (arch(1.0, &[(0.0, 7.0 / 6.0 * PI)]), arch(1.0, &[(0.0, PI / 2.0)]));
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let floor = |x0: f64| extrude_sheet(&xz, &[vec![line([x0, 0.0], [10.0, 0.0]), line([10.0, 0.0], [14.0, 4.0])]], -20.0, -10.0).unwrap();
        let (sheet, part) = (floor(-10.0), floor(0.0));
        assert_eq!(sheet.face_count(), 2);
        let at = [Vec3::new(5.0, 5.0, 1.0)];
        let past = crate::extend_surface(&quarter, &at, &natural(ExtendLimit::UpToBody(&sheet))).unwrap();
        assert!(rel(area(&past), 30.0 * (PI / 2.0 + 0.2_f64.det_asin())) < 1e-9, "{}", area(&past));
        let (grown, told) = kept_ends_to_meet([&quarter, &whole, &whole], [&part, &sheet, &sheet]).unwrap();
        assert!(grown.iter().all(Option::is_none), "{told:?}");
        let [side] = told.as_slice() else { panic!("{told:?}") };
        assert!(side.at.is_some_and(|p| (p - at[0]).len() < 1e-9) && side.left_short.is_some(), "{side:?}");
    }

    /// Surface Extend up to a whole sheet beside an arch, whose circle meets the sheet's surface short of
    /// a full turn: the quarter and the half arch of radius 5 about z = 1 (y = 2…8), from x = 5 down to
    /// z = 0, asin(1/5) of the circle on. The longest extension the search builds is the full turn, its
    /// far end back on the arch, and still ends on the floor's surface there: over y = 10…20 a floor of
    /// one face, one that lies right of the circle's middle only, and one of two level faces. A solid
    /// beside the arch has no border to run on past, and is not reached.
    #[test]
    fn an_arch_beside_a_sheet_ends_on_its_surface_short_of_a_full_turn() {
        let low = 0.2_f64.det_asin();
        let right = rect(&Plane::XY, 0.0, 10.0, 10.0, 20.0);
        let level = stitch(&[&rect(&Plane::XY, -10.0, 10.0, 0.0, 20.0), &right], 0.0).unwrap();
        assert_eq!(level.face_count(), 2);
        let at = [Vec3::new(5.0, 5.0, 1.0)];
        for sweep in [PI / 2.0, PI] {
            let arch = arch(1.0, &[(0.0, sweep)]);
            for (what, sheet) in [("one face", &rect(&Plane::XY, -10.0, 10.0, 10.0, 20.0)), ("right", &right), ("two level faces", &level)] {
                let out = crate::extend_surface(&arch, &at, &natural(ExtendLimit::UpToBody(sheet))).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(rel(area(&out), 30.0 * (sweep + low)) < 1e-9, "{what}: {}", area(&out));
            }
            let solid = crate::build::box_solid(Vec3::new(-10.0, 10.0, -2.0), Vec3::new(10.0, 20.0, 0.0)).unwrap();
            crate::extend_surface(&arch, &at, &natural(ExtendLimit::UpToBody(&solid))).unwrap_err();
        }
    }

    /// A side that a cut runs into is not extended, and that is told where it would have come down on
    /// the other sheet (#42906): the quarter of [`a_kept_part_is_extended_at_an_end_of_its_own`], cut
    /// along y = 5 too, whose foot ends at that cut.
    #[test]
    fn a_kept_side_that_runs_into_a_cut_is_told() {
        let whole = arch(1.0, &[(0.0, 7.0 / 6.0 * PI)]);
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 1.0), radius: 5.0, start: 0.0, sweep: PI / 2.0 }];
        let quarter = extrude_sheet(&xz, &[arc], -5.0, -2.0).unwrap();
        let floor = rect(&Plane::XY, 0.0, 0.0, 24.0_f64.sqrt(), 10.0);
        let sheet = floor_36215();
        let (grown, told) = kept_ends_to_meet([&quarter, &whole, &whole], [&floor, &sheet, &sheet]).unwrap();
        assert!(grown.iter().all(Option::is_none));
        assert!(matches!(told.as_slice(), [side] if side.left_short.as_ref().is_some_and(|why| why.contains("a cut runs into it"))), "{told:?}");
    }

    /// A part the next sheet passes by stays as it is (#41914): of an upright sheet y = 5,
    /// x = −10…50, 10 high, the part left of x = 0, and a sheet leaning over it from (40, 0) at 45°,
    /// which crosses it right of there. Its own end at x = −10 heads away; its bottom comes nearer
    /// the leaning sheet's plane run downwards, but runs into the cut: extended it would be a taller
    /// part, not a longer one.
    #[test]
    fn a_kept_part_the_next_sheet_passes_by_is_not_extended() {
        let upright = Plane { origin: Vec3::new(0.0, 5.0, 0.0), x: Vec3::X, y: Vec3::Z };
        let (sheet, part) = (rect(&upright, -10.0, 0.0, 50.0, 10.0), rect(&upright, -10.0, 0.0, 0.0, 10.0));
        let up = Vec3::new(1.0, 0.0, 1.0) * 0.5_f64.sqrt();
        let leaning = rect(&Plane { origin: Vec3::new(40.0, 0.0, 0.0), x: Vec3::Y, y: up }, 0.0, -5.0, 10.0, 20.0);
        let (grown, told) = kept_ends_to_meet([&part, &sheet, &sheet], [&leaning; 3]).unwrap();
        assert!(grown.iter().all(Option::is_none) && told.is_empty(), "{told:?}");
    }

    /// #36215: an arch whose two ends both stop short of the floor comes down to it at both, so
    /// each of the floor's two cuts has an edge of the arch on it and the two sew along both.
    ///
    /// The issue's arch: a half circle of radius 5 about z = 1. Its circle meets the floor at
    /// x = ±√24, where the floor is cut (x −√24…√24 kept, 2√24 × 10). Each end runs on round the
    /// circle from z = 1 down to z = 0, through asin(1/5) more of it: the arch keeps
    /// 5 (π + 2 asin(1/5)) × 6 = 106.330 (main grew one end: 100.289). In either order, and as
    /// an arch of two quarter faces (the path for surfaces of several faces).
    ///
    /// #32273's arch: radius 5 about z = 3, from z = 2 over the top to z = 2 (π + 2 asin(1/5)).
    /// Its circle meets the floor at x = ±4 (8 × 10 kept), and each end runs on from asin(1/5)
    /// below the centre to asin(3/5): 5 (π + 2 asin(3/5)) × 6 = 132.858 (main: 119.594).
    #[test]
    fn an_arch_short_of_the_floor_at_both_ends_comes_down_at_both() {
        let (s, t) = (0.2_f64.det_asin(), 0.6_f64.det_asin());
        let half = 2.0 * 24.0_f64.sqrt() * 10.0;
        let cases = [
            ("the half arch", arch(1.0, &[(0.0, PI)]), Vec3::new(0.0, 5.0, 6.0), false, half, 30.0 * (PI + 2.0 * s)),
            ("the half arch swapped", arch(1.0, &[(0.0, PI)]), Vec3::new(0.0, 5.0, 6.0), true, half, 30.0 * (PI + 2.0 * s)),
            (
                "the half arch of two faces",
                arch(1.0, &[(0.0, PI / 2.0), (PI / 2.0, PI / 2.0)]),
                Vec3::new(0.0, 5.0, 6.0),
                false,
                half,
                30.0 * (PI + 2.0 * s),
            ),
            (
                "the half arch of two faces swapped",
                arch(1.0, &[(0.0, PI / 2.0), (PI / 2.0, PI / 2.0)]),
                Vec3::new(0.0, 5.0, 6.0),
                true,
                half,
                30.0 * (PI + 2.0 * s),
            ),
            ("#32273's arch", arch(3.0, &[(-s, PI + 2.0 * s)]), Vec3::new(0.0, 5.0, 8.0), false, 80.0, 30.0 * (PI + 2.0 * t)),
            ("#32273's arch swapped", arch(3.0, &[(-s, PI + 2.0 * s)]), Vec3::new(0.0, 5.0, 8.0), true, 80.0, 30.0 * (PI + 2.0 * t)),
        ];
        for (what, a, top, swapped, floor_area, arch_area) in cases {
            let (tf, ta) = floor_and_arch(&a, top, swapped);
            assert!(rel(area(&tf), floor_area) < 1e-6, "{what}: floor {} against {floor_area}", area(&tf));
            assert!(rel(area(&ta), arch_area) < 1e-6, "{what}: arch {} against {arch_area}", area(&ta));
            let bb = measure(&ta).unwrap().bbox;
            assert!(bb.min.z.abs() < 1e-6, "{what}: the arch comes down to the floor: {bb:?}");
            let sewn = stitch(&[&tf, &ta], 0.0).unwrap();
            assert_eq!(crate::sewn_seams(&sewn).unwrap().len(), 2, "{what}: sewn under both ends");
            assert!(rel(area(&sewn), floor_area + arch_area) < 1e-6, "{what}: {}", area(&sewn));
        }
    }

    /// A line in two pieces is one side's (#36215): the half arch over a floor with a slot, y
    /// 8.5…9.5 from x = 4 out to x = 10, or its mirror image. The slot lies beside the arch (y 2…8)
    /// and parts the line the floor is cut along under one end, x = √24, into y 0…8.5 and 9.5…10.
    /// The end that came down on the longer piece can't reach the shorter one, and both ends
    /// were taken for left short because of it (one grown: 100.289).
    ///
    /// The arch comes down at both, 5 (π + 2 asin(1/5)) × 6 as without the slot; the floor keeps
    /// 2√24 × 10 less the slot's (√24 − 4) × 1. In either order.
    #[test]
    fn an_arch_comes_down_at_both_ends_beside_a_slot_in_the_floor() {
        let (root, a) = (24.0_f64.sqrt(), arch(1.0, &[(0.0, PI)]));
        let (floor_area, arch_area) = (20.0 * root - (root - 4.0), 30.0 * (PI + 2.0 * 0.2_f64.det_asin()));
        let (on_floor, top) = (TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, 6.0)));
        for side in [1.0, -1.0] {
            let outline = [(-10.0, 0.0), (10.0, 0.0), (10.0, 8.5), (4.0, 8.5), (4.0, 9.5), (10.0, 9.5), (10.0, 10.0), (-10.0, 10.0)];
            let mut corners = outline.map(|(x, y)| Vec2::new(side * x, y));
            if side < 0.0 {
                corners.reverse();
            }
            let outer = Loop2::polygon(&corners);
            let floor = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
            let (ta, tf, further) = mutual_trim_noted(&a, &floor, top, on_floor, true, ShortSides::Every).unwrap();
            let (sf, sa, also) = mutual_trim_noted(&floor, &a, on_floor, top, true, ShortSides::Every).unwrap();
            for (tf, ta, further) in [(tf, ta, further), (sf, sa, also)] {
                assert!(rel(area(&tf), floor_area) < 1e-6, "slot at {side}: floor {} against {floor_area}", area(&tf));
                assert!(rel(area(&ta), arch_area) < 1e-6, "slot at {side}: arch {} against {arch_area}", area(&ta));
                assert!(matches!(further.as_slice(), [one] if one.left_short.is_none()), "slot at {side}: {further:?}");
            }
        }
    }

    /// An arch short of the floor at one end only grows at that end, as before #36215: a quarter
    /// circle of radius 5 about z = 1 from (5, 1) up to the top (0, 6), whose top end runs level,
    /// toward no floor. The floor is still cut at x = ±√24 where the circle meets it (2√24 × 10
    /// kept, as main keeps it); the arch comes down at (5, 1) only, through asin(1/5) more of its
    /// circle: 5 (π/2 + asin(1/5)) × 6, sewn along one seam.
    #[test]
    fn a_quarter_arch_short_of_the_floor_grows_at_its_one_short_end() {
        let s = 0.2_f64.det_asin();
        let floor_area = 2.0 * 24.0_f64.sqrt() * 10.0;
        let arch_area = 30.0 * (PI / 2.0 + s);
        for swapped in [false, true] {
            let (tf, ta) = floor_and_arch(&arch(1.0, &[(0.0, PI / 2.0)]), Vec3::new(3.0, 5.0, 5.0), swapped);
            assert!(rel(area(&tf), floor_area) < 1e-6, "{swapped}: floor {}", area(&tf));
            assert!(rel(area(&ta), arch_area) < 1e-6, "{swapped}: arch {}", area(&ta));
            let sewn = stitch(&[&tf, &ta], 0.0).unwrap();
            assert_eq!(crate::sewn_seams(&sewn).unwrap().len(), 1, "{swapped}");
        }
    }

    /// A side found short that can't be continued to the target leaves main's result, grown at its
    /// one side, with a note naming the side and why, rather than a refusal: main's sheet is
    /// valid, only incomplete. The half arch of
    /// [`an_arch_short_of_the_floor_at_both_ends_comes_down_at_both`] grown at its +x end (to
    /// z = 0), with the floor cut under both ends; the target asked of its other end is the plane
    /// z = −4.5, which its circle (lowest at z = −4) never reaches though both its ends head down
    /// toward it. So the side at (−5, 5, 1) is found, can't be continued, and is named; the arch
    /// and the floor's cut are main's, bit for bit.
    #[test]
    fn a_short_side_that_cant_be_continued_is_left_short_saying_so() {
        let (floor, a) = (floor_36215(), arch(1.0, &[(0.0, PI)]));
        let on_floor = SplitTool::Face { body: &floor, face: 0 };
        let plus = boundary(&a).unwrap().edges.iter().map(|(mid, _)| *mid).find(|mid| mid.x > 4.9).unwrap();
        let grown = Grown { body: crate::extend_surface(&a, &[plus], &natural(ExtendLimit::UpTo(&on_floor))).unwrap(), at: vec![plus] };
        let cut = cut_by(&floor, &SplitTool::Face { body: &grown.body, face: 0 }, TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)), true, "first").unwrap();
        assert_eq!(unmet_cuts(&grown.body, &floor, &cut).unwrap().0.len(), 1, "the floor's cut under the −x end is unmet");
        let below = SplitTool::Plane(Plane::new(Vec3::new(0.0, 0.0, -4.5), Vec3::X, Vec3::Y).unwrap());
        let target = Target { one: true, tool: &below, sheet: &floor };
        let (ta, tf, note) = every_short_side(&a, &grown, &target, &floor, cut.clone(), None, ShortSides::Every, "second").unwrap();
        assert_eq!((area(&ta), area(&tf)), (area(&grown.body), area(&cut)), "main's result");
        let note = note.iter().find_map(FurtherSide::note).unwrap();
        assert!(
            note.contains("the second surface is extended at one side only: its side at (-5.000, 5.000, 1.000) stops short of the other too")
                && note.contains("can't be continued to the other"),
            "{note}"
        );
    }

    /// An arch whose two ends stop short of the floor by very different amounts, so far apart
    /// round its circle that one extension can't reach the floor at both: main's result, grown
    /// at the nearer end, with a note naming the other. The circle of radius 5 about z = 4 meets
    /// the floor at sin θ = −4/5 (x = ±3, the floor keeping 6 × 10 = 60). The arch runs from
    /// θ = −50° (z ≈ 0.17, the nearer end) over the top to 150° (z = 6.5). Both ends head down
    /// toward the floor, the first 53.13° − 50° from it, the second 233.13° − 150° = 83.13°. An
    /// extension grows both by one length, and 200° + 2 × 83.13° is past a full turn, so it is
    /// refused at every length that reaches the floor at 150°. So the arch keeps main's growth to
    /// the floor at its −50° end: 5 (200° + 3.13°) × 6 = 30 (5π/6 + asin(4/5)), and the note names
    /// the side at 150°, (−5 cos 30°, 5, 6.5) = (−4.330, 5, 6.5). The floor's cut under it,
    /// x = −3, lies nearer the near end's middle (5 cos 50°, 5, 0.17), √(6.21² + 0.17²) ≈ 6.22
    /// away, than the far end's, √(1.33² + 6.5²) ≈ 6.63: it is matched to the far end because the
    /// side grown already is never matched again.
    #[test]
    fn an_arch_whose_far_end_cant_be_brought_down_too_is_left_short_saying_so() {
        let (floor, a) = (floor_36215(), arch(4.0, &[(-50.0_f64.to_radians(), 200.0_f64.to_radians())]));
        let (tf, ta, note) = mutual_trim_noted(
            &floor,
            &a,
            TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)),
            TrimKeep::Side(Vec3::new(0.0, 5.0, 9.0)),
            true,
            ShortSides::Every,
        )
        .unwrap();
        assert!(rel(area(&tf), 60.0) < 1e-6, "floor {}", area(&tf));
        let want = 30.0 * (5.0 * PI / 6.0 + 0.8_f64.det_asin());
        assert!(rel(area(&ta), want) < 1e-6, "arch {} against {want}", area(&ta));
        let note = note.iter().find_map(FurtherSide::note).unwrap();
        assert!(note.contains("the second surface is extended at one side only: its side at (-4.330, 5.000, 6.500)"), "{note}");
    }

    /// The side nearest the other's surface is not grown where it would come down beside the other
    /// sheet and meet nothing, while another side meets it (#36215); in either order.
    /// - The arch of radius 5 about z = 0, y 2…8, from 20° to 150°, over a floor z = −5/2 that ends
    ///   at x = −5/2: its circle reaches the floor's plane at −30° and 210°, x = ±(5/2)√3 ≈ ±4.330, so the
    ///   20° end, the nearer one, comes down beside the floor. The arch runs on from 150° to 210°
    ///   alone: 5 × 190° × 6 = 30 × 19π/18, and the floor, x −20…−5/2 and y 0…10, keeps
    ///   (20 − (5/2)√3) × 10. With a floor whose own side is where the 20° end lands, x −20…(5/2)√3,
    ///   that end meets the side and stays grown: 5 × 240° × 6 = 40π.
    /// - The square of side 12√2 in the plane y = 20 standing on its corner (0, 2) in x and z, its two
    ///   lower sides as near the floor z = 0. Only the left one is over the floor x −40…−5, y 0…40. It
    ///   runs on square to itself by 2√2 at the corner and 14√2 at the far end: 288 + 12√2 × 8√2 = 480,
    ///   and the floor keeps 35 × 20.
    ///
    /// The trim says of the side it grows instead whether the nearest was let go.
    #[test]
    fn a_side_that_would_come_down_beside_the_other_sheet_is_not_grown() {
        let flat = |z: f64| Plane::new(Vec3::new(0.0, 0.0, z), Vec3::X, Vec3::Y).unwrap();
        let foot = 2.5 * 3.0_f64.sqrt();
        let ends = arch(0.0, &[(PI / 9.0, 13.0 * PI / 18.0)]);
        let h = 0.5_f64.sqrt();
        let square = rect(&Plane::new(Vec3::new(0.0, 20.0, 2.0), Vec3::new(h, 0.0, h), Vec3::new(-h, 0.0, h)).unwrap(), 0.0, 0.0, 12.0 / h, 12.0 / h);
        let (top, kept) = (Vec3::new(0.0, 5.0, 5.0), Vec3::new(-10.0, 5.0, -2.5));
        let cases = [
            ("arch beside", &ends, rect(&flat(-2.5), -20.0, 0.0, -2.5, 10.0), top, kept, 30.0 * 19.0 * PI / 18.0, 10.0 * (20.0 - foot), true),
            ("arch on its side", &ends, rect(&flat(-2.5), -20.0, 0.0, foot, 10.0), top, kept, 40.0 * PI, 10.0 * (20.0 - foot), false),
            ("square", &square, rect(&flat(0.0), -40.0, 0.0, -5.0, 40.0), Vec3::new(0.0, 20.0, 14.0), Vec3::new(-39.0, 5.0, 0.0), 480.0, 700.0, true),
        ];
        for (what, x, floor, on_x, on_floor, want_x, want_floor, let_go) in &cases {
            let (kx, kf) = (TrimKeep::Side(*on_x), TrimKeep::Side(*on_floor));
            for swapped in [false, true] {
                let (tx, tf, further) = if swapped {
                    let (tf, tx, further) = mutual_trim_noted(floor, x, kf, kx, true, ShortSides::Every).unwrap();
                    (tx, tf, further)
                } else {
                    mutual_trim_noted(x, floor, kx, kf, true, ShortSides::Every).unwrap()
                };
                let [side] = further.as_slice() else { panic!("{what}, swapped {swapped}: {further:?}") };
                assert_eq!((side.nearest_let_go, &side.left_short), (*let_go, &None), "{what}, swapped {swapped}");
                assert!(rel(area(&tx), *want_x) < 1e-6, "{what}, swapped {swapped}: {} against {want_x}", area(&tx));
                assert!(rel(area(&tf), *want_floor) < 1e-6, "{what}, swapped {swapped}: floor {} against {want_floor}", area(&tf));
            }
        }
    }

    /// A side that comes down beside the other sheet is not let go for a farther one it shares a corner
    /// with, which would touch the other with its tip and run on along the other's surface; in either
    /// order. Both sheets here stand in x = 0.
    /// - y −20…10.5, z 4…14, before the plane y = 10 + z/2. The end y = 10.5 grows by 3/2 at z = 4 and
    ///   13/2 at z = 14: 305 + 40 = 345. The other, x (z − 2)/4…20 and z −2…14 of that plane, begins at
    ///   x = 1/2 there, but crosses x = 0 below z = 2 and is cut there: (304 − 2) √5/2 is kept. Extended
    ///   at the bottom, z = 4, instead, the first comes to that cut from z = 1 on, and to the plane
    ///   down to z = −60: 1326.75.
    /// - y 0…20, z 0…15, under the plane z = 27 − y/2. The top grows by 12 at y = 0 and 2 at y = 20: 440.
    ///   The other, x −5…30 and y 22…26, begins 2 beside it, and keeps 30 × 4 × √5/2. Extended at the
    ///   end y = 20 instead, the first is 585, and only y 24…26 of its end, 24…54, on the other.
    #[test]
    fn a_side_beside_the_other_sheet_is_not_let_go_for_a_farther_one_at_its_corner() {
        let slope = 5.0_f64.sqrt() / 2.0;
        let upright = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let sheet = |plane: &Plane, corners: [(f64, f64); 4]| {
            let outer = Loop2::polygon(&corners.map(|(u, v)| Vec2::new(u, v * slope)));
            patch_region(plane, &Region2 { outer, holes: vec![] }).unwrap()
        };
        let steep = Plane::new(Vec3::new(0.0, 10.0, 0.0), Vec3::X, Vec3::new(0.0, 0.5, 1.0) * (1.0 / slope)).unwrap();
        let shallow = Plane::new(Vec3::new(0.0, 0.0, 27.0), Vec3::X, Vec3::new(0.0, 1.0, -0.5) * (1.0 / slope)).unwrap();
        let cases = [
            (
                "end",
                rect(&upright, -20.0, 4.0, 10.5, 14.0),
                sheet(&steep, [(-1.0, -2.0), (20.0, -2.0), (20.0, 14.0), (3.0, 14.0)]),
                Vec3::new(0.0, -5.0, 9.0),
                Vec3::new(10.0, 13.0, 6.0),
                345.0,
                302.0 * slope,
            ),
            (
                "top",
                rect(&upright, 0.0, 0.0, 20.0, 15.0),
                sheet(&shallow, [(-5.0, 22.0), (30.0, 22.0), (30.0, 26.0), (-5.0, 26.0)]),
                Vec3::new(0.0, 10.0, 5.0),
                Vec3::new(15.0, 24.0, 15.0),
                440.0,
                120.0 * slope,
            ),
        ];
        for (what, x, other, on_x, on_other, want_x, want_other) in &cases {
            let (kx, ko) = (TrimKeep::Side(*on_x), TrimKeep::Side(*on_other));
            for swapped in [false, true] {
                let (tx, to, further) = if swapped {
                    let (to, tx, further) = mutual_trim_noted(other, x, ko, kx, true, ShortSides::Every).unwrap();
                    (tx, to, further)
                } else {
                    mutual_trim_noted(x, other, kx, ko, true, ShortSides::Every).unwrap()
                };
                assert!(further.is_empty(), "{what}, swapped {swapped}: {further:?}");
                assert!(rel(area(&tx), *want_x) < 1e-6, "{what}, swapped {swapped}: {} against {want_x}", area(&tx));
                assert!(rel(area(&to), *want_other) < 1e-6, "{what}, swapped {swapped}: {} against {want_other}", area(&to));
            }
        }
    }

    /// The trim tells the further side it extends a surface at, and extends it at the nearest alone
    /// where that is asked for (#36215). A shelf z = −1 from x = −1 to 8, y 2…8, between the walls
    /// of the trough (−3, 3), (0, −5), (9, −3), (11, 3) in x and z: the left wall crosses z = −1
    /// at x = −3/2, the right one at x = 29/3. So the shelf comes out to both, 67/6 × 6 = 67, and
    /// the side at x = 8 is the further one (5/3 away, the other 1/2); at the nearest alone it is
    /// 19/2 × 6 = 57, as before every side was, and nothing is told.
    #[test]
    fn a_trim_tells_the_further_side_it_extends_at_and_takes_the_nearest_alone_when_asked() {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let corners = [(-3.0, 3.0), (0.0, -5.0), (9.0, -3.0), (11.0, 3.0)].map(|(x, z)| Vec2::new(x, z));
        let chain: Vec<Seg2> = corners.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
        let trough = extrude_sheet(&xz, &[chain], -8.0, -2.0).unwrap();
        let shelf = rect(&Plane::new(Vec3::new(0.0, 0.0, -1.0), Vec3::X, Vec3::Y).unwrap(), -1.0, 2.0, 8.0, 8.0);
        let (on_shelf, under) = (TrimKeep::Side(Vec3::new(4.0, 5.0, -1.0)), TrimKeep::Side(Vec3::new(4.5, 5.0, -4.0)));
        let (ts, _, further) = mutual_trim_noted(&shelf, &trough, on_shelf, under, true, ShortSides::Every).unwrap();
        assert!(rel(area(&ts), 67.0) < 1e-6, "{}", area(&ts));
        let [side] = further.as_slice() else { panic!("{further:?}") };
        assert_eq!((side.surface, &side.left_short), ("first", &None));
        assert!((side.at.unwrap() - Vec3::new(8.0, 5.0, -1.0)).len() < 1e-9, "{side:?}");
        let (ts, _, further) = mutual_trim_noted(&shelf, &trough, on_shelf, under, true, ShortSides::Nearest).unwrap();
        assert!(rel(area(&ts), 57.0) < 1e-6 && further.is_empty(), "{} {further:?}", area(&ts));
    }

    /// An end a hair above its target still heads toward it (#36215's review): the half arch of
    /// radius 5 about z = 0.001 (ends 0.001 above the floor z = 0). A step of a thousandth of the
    /// arch's size (about 0.013) out across an end would land below the floor, its gap larger
    /// than the end's; the step is at most half the gap, 0.0005, down the circle, which brings
    /// the gap to about 0.0005, well over [`touch_of`] nearer. So both generators (x = ±5) head
    /// toward the floor, and the two arcs (y = 2, 8), stepping along y, do not.
    #[test]
    fn an_end_a_hair_above_the_target_heads_toward_it() {
        let (floor, a) = (floor_36215(), arch(0.001, &[(0.0, PI)]));
        let on_floor = SplitTool::Face { body: &floor, face: 0 };
        let gap = Target { one: true, tool: &on_floor, sheet: &floor }.gap(&a).unwrap();
        let rim = boundary(&a).unwrap();
        let record = crate::native::brep_record(&a).unwrap();
        assert_eq!(rim.edges.len(), 4);
        for ((mid, _), edge) in rim.edges.iter().zip(&rim.edge_ids) {
            let end = mid.x.abs() > 4.9;
            assert_eq!(heads_toward(&a, &record, *edge, *mid, &gap).unwrap(), end, "the edge at {mid}");
        }
    }

    /// #36215's review: a shelf inside a pipe, short of it at both ends. The pipe is the bottom
    /// half of the circle of radius 5 about z = 0 along y = 2…8, the shelf the plane z = −1 from
    /// x = −3 to 3. The shelf's plane cuts the pipe at x = ±√24, the pipe keeping its bottom
    /// between them, 5 (π − 2 asin(1/5)) × 6; the shelf comes out to both, 2√24 × 6 (0.69.0 and
    /// main grew it at one end, (3 + √24) × 6), and the two sew along two seams. In either order.
    #[test]
    fn a_shelf_short_of_a_pipe_at_both_ends_comes_out_to_it_at_both() {
        let pipe = arch(0.0, &[(PI, PI)]);
        let shelf = rect(&Plane::new(Vec3::new(0.0, 0.0, -1.0), Vec3::X, Vec3::Y).unwrap(), -3.0, 2.0, 3.0, 8.0);
        let (on_shelf, bottom) = (TrimKeep::Side(Vec3::new(0.0, 5.0, -1.0)), TrimKeep::Side(Vec3::new(0.0, 5.0, -5.0)));
        let (pipe_area, shelf_area) = (30.0 * (PI - 2.0 * 0.2_f64.det_asin()), 12.0 * 24.0_f64.sqrt());
        for swapped in [false, true] {
            let (ts, tp) = if swapped {
                let (tp, ts) = mutual_trim(&pipe, &shelf, bottom, on_shelf, true).unwrap();
                (ts, tp)
            } else {
                mutual_trim(&shelf, &pipe, on_shelf, bottom, true).unwrap()
            };
            assert!(rel(area(&ts), shelf_area) < 1e-6, "{swapped}: shelf {} against {shelf_area}", area(&ts));
            assert!(rel(area(&tp), pipe_area) < 1e-6, "{swapped}: pipe {} against {pipe_area}", area(&tp));
            let sewn = stitch(&[&ts, &tp], 0.0).unwrap();
            assert_eq!(crate::sewn_seams(&sewn).unwrap().len(), 2, "{swapped}");
        }
    }

    /// #39121: `mutual_trim_extending_first` extends only the first surface when `extend_a` is
    /// set and refuses whenever the second surface stops short past `max_second_gap` (returning
    /// `SecondTrim::Short { gap }` with the measured gap), while still extending the second
    /// surface when its gap all along the nearest boundary edge(s) is at most `max_second_gap`.
    #[test]
    fn mutual_trim_extending_first_never_extends_the_second_surface() {
        let floor = rect(&Plane::XY, -10.0, -10.0, 10.0, 10.0);
        let short_wall = wall_at(0.0, -10.0, 10.0, 3.0, 10.0);
        let kf = TrimKeep::Side(Vec3::new(-5.0, 0.0, 0.0));
        let kw = TrimKeep::Side(Vec3::new(0.0, 0.0, 6.0));
        let SecondTrim::Short { gap } = mutual_trim_extending_first(&floor, &short_wall, kf, kw, true, 0.01, ShortSides::Every).unwrap() else {
            panic!("expected Short");
        };
        assert!((gap - 3.0).abs() < 1e-9, "gap={gap}");
        let SecondTrim::Short { gap } = mutual_trim_extending_first(&floor, &short_wall, kf, kw, false, 0.0, ShortSides::Every).unwrap() else {
            panic!("expected Short");
        };
        assert!((gap - 3.0).abs() < 1e-9, "gap={gap}");

        // Tiny gap at 0.01 mm is extended when `max_second_gap = 0.01`, refused when `0.0`.
        let hairline_wall = wall_at(0.0, -10.0, 10.0, 0.01, 10.0);
        let SecondTrim::Trimmed { a: tf, b: tw, extended_second, .. } =
            mutual_trim_extending_first(&floor, &hairline_wall, kf, kw, true, 0.01, ShortSides::Every).unwrap()
        else {
            panic!("expected Trimmed at 0.01 mm");
        };
        assert!(extended_second.is_some_and(|g| (g - 0.01).abs() < 1e-9), "extended_second={extended_second:?}");
        assert!(rel(area(&tf), 200.0) < 1e-6 && rel(area(&tw), 200.0) < 1e-6, "{} {}", area(&tf), area(&tw));
        assert!(
            matches!(mutual_trim_extending_first(&floor, &hairline_wall, kf, kw, false, 0.0, ShortSides::Every).unwrap(), SecondTrim::Short { gap } if (gap - 0.01).abs() < 1e-9)
        );

        // Just above 0.01 mm (0.015 mm) is refused with the measured gap.
        let just_over_wall = wall_at(0.0, -10.0, 10.0, 0.015, 10.0);
        let SecondTrim::Short { gap } = mutual_trim_extending_first(&floor, &just_over_wall, kf, kw, true, 0.01, ShortSides::Every).unwrap() else {
            panic!("expected Short at 0.015 mm");
        };
        assert!((gap - 0.015).abs() < 1e-9, "gap={gap}");

        // Multi-face second surface stopping short of the floor: also `Short`.
        let split_wall = stitch(&[&wall_at(0.0, -10.0, 0.0, 3.0, 10.0), &wall_at(0.0, 0.0, 10.0, 3.0, 10.0)], 0.0).unwrap();
        assert!(
            matches!(mutual_trim_extending_first(&floor, &split_wall, kf, kw, true, 0.01, ShortSides::Every).unwrap(), SecondTrim::Short { gap } if (gap - 3.0).abs() < 1e-9)
        );

        // Both short: extending the first alone still leaves the second short -> `Short`.
        let short_floor = rect(&Plane::XY, -10.0, -10.0, -2.0, 10.0);
        assert!(
            matches!(mutual_trim_extending_first(&short_floor, &short_wall, kf, kw, true, 0.01, ShortSides::Every).unwrap(), SecondTrim::Short { gap } if (gap - 3.0).abs() < 1e-9)
        );

        // First short, second reaches: `extend_a = true` extends the first and succeeds with `extended_second = None`.
        let reaching_wall = wall_at(0.0, -10.0, 10.0, 0.0, 10.0);
        let SecondTrim::Trimmed { a: tf, b: tw, extended_second, .. } =
            mutual_trim_extending_first(&short_floor, &reaching_wall, kf, kw, true, 0.01, ShortSides::Every).unwrap()
        else {
            panic!("expected Trimmed");
        };
        assert!(extended_second.is_none());
        assert!(rel(area(&tf), 200.0) < 1e-6 && rel(area(&tw), 200.0) < 1e-9, "{} {}", area(&tf), area(&tw));

        // Multi-face non-coplanar first surface short of the wall: extends the first surface first,
        // succeeding when the fixed wall reaches the grown surface and returning `Short` when
        // the fixed wall still stops short.
        let l_floor = stitch(&[&short_floor, &wall_at(-10.0, -10.0, 10.0, 0.0, 5.0)], 0.0).unwrap();
        let SecondTrim::Trimmed { a: tf, b: tw, extended_second, .. } =
            mutual_trim_extending_first(&l_floor, &reaching_wall, kf, kw, true, 0.01, ShortSides::Every).unwrap()
        else {
            panic!("expected Trimmed");
        };
        assert!(extended_second.is_none());
        assert!(rel(area(&tf), 300.0) < 1e-6 && rel(area(&tw), 200.0) < 1e-9, "{} {}", area(&tf), area(&tw));
        assert!(
            matches!(mutual_trim_extending_first(&l_floor, &short_wall, kf, kw, true, 0.01, ShortSides::Every).unwrap(), SecondTrim::Short { gap } if (gap - 3.0).abs() < 1e-9)
        );

        // Multi-face non-coplanar second surface stopping short while the first is also short:
        // returns `Short` instead of failing to extend the first up to the unreachable corner.
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let short_corner = stitch(&[&wall_at(0.0, -10.0, 0.0, 3.0, 10.0), &rect(&xz, 0.0, 3.0, 10.0, 10.0)], 0.0).unwrap();
        assert!(
            matches!(mutual_trim_extending_first(&short_floor, &short_corner, kf, kw, true, 0.01, ShortSides::Every).unwrap(), SecondTrim::Short { gap } if (gap - 3.0).abs() < 1e-9)
        );
    }

    /// #44302: a flat floor that crosses a half-cylinder wall at its two sides while stopping
    /// short of the wall in the middle is extended at its far edge when `extend` and
    /// `ShortSides::Every` are on, closing the open slot in either argument order, while
    /// `extend = false`, `ShortSides::Nearest`, and a narrow wall on a wide floor stay unchanged.
    #[test]
    fn mutual_trim_extends_crossing_floor_to_close_curved_wall_slot() {
        let half_wall = || {
            let arc = vec![Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.0, sweep: std::f64::consts::PI }];
            extrude_sheet(&Plane::XY, &[arc], -10.0, 20.0).unwrap()
        };
        let floor = rect(&Plane::XY, -20.0, 0.0, 20.0, 10.0);
        let wall = half_wall();
        let kf = TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0));
        let kw = TrimKeep::Side(Vec3::new(0.0, 20.0, 10.0));
        let half_disc = 0.5 * std::f64::consts::PI * 20.0 * 20.0;
        let upper_wall = 20.0 * std::f64::consts::PI * 20.0;

        // Both argument orders close the slot cleanly into the exact half-disc + upper wall.
        let (tf, tw, notes) = mutual_trim_noted(&floor, &wall, kf, kw, true, ShortSides::Every).unwrap();
        assert!(notes.iter().all(|n| n.note().is_none()), "{notes:?}");
        assert!(rel(area(&tf), half_disc) < 1e-5, "floor area {}", area(&tf));
        assert!(rel(area(&tw), upper_wall) < 1e-5, "wall area {}", area(&tw));
        let sewn = stitch(&[&tf, &tw], 0.0).unwrap();
        assert_eq!(boundary(&sewn).unwrap().ids.len(), 4, "only outer perimeter stays open");

        let (tw2, tf2, notes2) = mutual_trim_noted(&wall, &floor, kw, kf, true, ShortSides::Every).unwrap();
        assert!(notes2.iter().all(|n| n.note().is_none()), "{notes2:?}");
        assert!(rel(area(&tf2), half_disc) < 1e-5, "reversed floor area {}", area(&tf2));
        assert!(rel(area(&tw2), upper_wall) < 1e-5, "reversed wall area {}", area(&tw2));

        // Asymmetric floor still maps its clipped far edge back to the original edge.
        let asym = rect(&Plane::XY, -20.0, 0.0, 25.0, 10.0);
        let (tfa, _, notes_a) = mutual_trim_noted(&asym, &wall, kf, kw, true, ShortSides::Every).unwrap();
        assert!(notes_a.iter().all(|n| n.note().is_none()), "{notes_a:?}");
        assert!(rel(area(&tfa), half_disc) < 1e-5, "asymmetric floor area {}", area(&tfa));

        // Three-face stitched coplanar floor extends all three pieces across the middle slot.
        let three_floor = stitch(
            &[&rect(&Plane::XY, -20.0, 0.0, -5.0, 10.0), &rect(&Plane::XY, -5.0, 0.0, 5.0, 10.0), &rect(&Plane::XY, 5.0, 0.0, 20.0, 10.0)],
            0.0,
        )
        .unwrap();
        let (tf3, _, notes3) = mutual_trim_noted(&three_floor, &wall, kf, kw, true, ShortSides::Every).unwrap();
        assert!(notes3.iter().all(|n| n.note().is_none()), "{notes3:?}");
        assert!(rel(area(&tf3), half_disc) < 1e-5, "3-face stitched floor area {}", area(&tf3));

        // Floor stopping short on both +y and -y inside a full cylinder closes into the full disc.
        let full_cyl = {
            let a1 = vec![Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.0, sweep: std::f64::consts::PI }];
            let a2 = vec![Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: std::f64::consts::PI, sweep: std::f64::consts::PI }];
            stitch(&[&extrude_sheet(&Plane::XY, &[a1], -10.0, 20.0).unwrap(), &extrude_sheet(&Plane::XY, &[a2], -10.0, 20.0).unwrap()], 0.0).unwrap()
        };
        let strip = rect(&Plane::XY, -20.0, -10.0, 20.0, 10.0);
        let (t_disc, _, notes_full) = mutual_trim_noted(&strip, &full_cyl, TrimKeep::Side(Vec3::ZERO), kw, true, ShortSides::Every).unwrap();
        assert!(notes_full.iter().all(|n| n.note().is_none()), "{notes_full:?}");
        assert!(rel(area(&t_disc), 2.0 * half_disc) < 1e-5, "full disc area {}", area(&t_disc));

        // With extend = false or ShortSides::Nearest, the floor is left unextended (~382.64 mm^2).
        let (tf_no, _, _) = mutual_trim_noted(&floor, &wall, kf, kw, false, ShortSides::Every).unwrap();
        assert!(area(&tf_no) < 390.0 && area(&tf_no) > 375.0, "extend=false area {}", area(&tf_no));
        let (tf_near, _, _) = mutual_trim_noted(&floor, &wall, kf, kw, true, ShortSides::Nearest).unwrap();
        assert!(area(&tf_near) < 390.0 && area(&tf_near) > 375.0, "Nearest area {}", area(&tf_near));

        // Narrow wall crossing a wider floor is NOT widened sideways.
        let wide_floor = rect(&Plane::XY, -20.0, -10.0, 20.0, 10.0);
        let narrow_wall = wall_at(0.0, -10.0, 10.0, -5.0, 10.0);
        let (tw_f, tw_w, _) = mutual_trim_noted(
            &wide_floor,
            &narrow_wall,
            TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)),
            TrimKeep::Side(Vec3::new(0.0, 0.0, 5.0)),
            true,
            ShortSides::Every,
        )
        .unwrap();
        assert!(rel(area(&tw_f), 400.0) < 1e-6, "wide floor {}", area(&tw_f));
        assert!(rel(area(&tw_w), 200.0) < 1e-6, "narrow wall must not widen: {}", area(&tw_w));

        // Slanted narrow trapezoid wall (wider at top than bottom) crossing a wider floor is also
        // NOT widened sideways because its slanted sides' top endpoints do not lie on the cut line.
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let trap_pts = [Vec2::new(-8.0, -5.0), Vec2::new(8.0, -5.0), Vec2::new(12.0, 10.0), Vec2::new(-12.0, 10.0)];
        let trap_wall = patch_region(&xz, &Region2 { outer: Loop2::polygon(&trap_pts), holes: vec![] }).unwrap();
        let (_, tw_trap, _) = mutual_trim_noted(
            &wide_floor,
            &trap_wall,
            TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)),
            TrimKeep::Side(Vec3::new(0.0, 0.0, 5.0)),
            true,
            ShortSides::Every,
        )
        .unwrap();
        let want_trap = 640.0 / 3.0;
        assert!(rel(area(&tw_trap), want_trap) < 1e-5, "slanted narrow wall must not widen: {} vs {want_trap}", area(&tw_trap));

        // Both surfaces crossing with bounded middle slots (a flat floor short of a half-cylinder
        // wall, and that wall short at its bottom of an arched floor): both extensions survive in
        // the final pair. Here a half-cylinder wall along Z with a rectangular cutout in its lower
        // half (stopping short of z = 0 in the middle? Even simpler: two perpendicular half-cylinders
        // or a notched floor + notched wall). Use a flat floor [-20, 20] x [0, 10] and a curved
        // wall extruded from z = -10..20 whose bottom is trimmed at z = 0 on the sides while
        // keeping its top — already tested above; test both planar triangles with bounded slots via
        // two curved sheets: cylinder 1 (x^2 + y^2 = 20^2, y >= 0, z in [-20, 10]) and cylinder 2
        // (x^2 + z^2 = 20^2, z >= 0, y in [-20, 10]). Each crosses the other at its two sides and
        // stops short in the middle (y = 10 vs y = 20, and z = 10 vs z = 20).
        let cyl_y =
            extrude_sheet(&Plane::XY, &[vec![Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.0, sweep: std::f64::consts::PI }]], -20.0, 10.0)
                .unwrap();
        let cyl_z = extrude_sheet(&xz, &[vec![Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.0, sweep: std::f64::consts::PI }]], -10.0, 20.0)
            .unwrap();
        let (tc1, tc2, notes_both) = mutual_trim_noted(
            &cyl_y,
            &cyl_z,
            TrimKeep::Side(Vec3::new(0.0, 20.0, -5.0)),
            TrimKeep::Side(Vec3::new(0.0, -5.0, 20.0)),
            true,
            ShortSides::Every,
        )
        .unwrap();
        assert!(notes_both.iter().all(|n| n.note().is_none()), "both-short notes: {notes_both:?}");
        let sewn_both = stitch(&[&tc1, &tc2], 0.0).unwrap();
        // Both cylinders meet all along their intersection curve (z = y for x in [-20, 20]):
        // only the 6 outer perimeter edges (3 on each cylinder: two straight ends + one back arc) stay open.
        assert_eq!(boundary(&sewn_both).unwrap().ids.len(), 6, "both extensions must stay closed along the seam");
    }
}
