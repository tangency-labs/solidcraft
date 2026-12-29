//! Trim: a surface body cut where a tool meets it (a plane, another body's face or complete
//! bounded sheet, or sketch curves swept onto it or dropped square onto it), keeping the side
//! of a point or the regions points pick; and Mutual Trim: two surfaces cut by each other, each
//! keeping its picked side, extended to meet first when one stops short of the other.

use std::collections::{BTreeMap, BTreeSet};

use scx_boolean::stop::{Reach, Start, Stop, StopCause, StopError};
use scx_boolean::{BooleanError, BooleanRefusal, BooleanUnsupported, Cut, DroppedRefusal, TrimRefusal};
use scx_brep::{EdgeId, EdgeShape, FaceId, VertexId};
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use solidcraft_geom::prelude::*;
use solidcraft_values::{Plane, Seg2, Vec3};

use crate::body::{Body, PointClass};
use crate::bridge::SurfaceEval;
use crate::failure::location::{Placed, Site, place};
use crate::scx::{made, with_cx};
use crate::splitface::{CutFailed, Held, Reach as SideReach, SplitTool, ToolSide, zone_of};
use crate::surface_extend::{ExtendLimit, ExtendMode, ExtendOptions};
use crate::text::point_text;
use crate::{KernelError, Result};

/// How far past the other surface a piece must go to be across it (mm): scx's default zone, the
/// same for every size of body.
const ZONE: f64 = scx_num::consts::ZONE_DEFAULT;

/// Most points one trim picks with.
const MAX_PICKS: usize = 10_000;

pub use solidcraft_kernel_api::{FurtherSide, OtherThere, ShortSides, TrimKeep};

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

fn xp(v: Vec3) -> Point3 {
    Point3::new(v.x, v.y, v.z)
}

fn v3(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// An scx result held with its history over `[body]`, marked as an authored boundary.
fn held(body: &Body, done: scx_brep::op::Done<scx_boolean::NoItems>) -> Result<Body> {
    crate::scx::warned::say_all("trim", Some(body), &done.report.warnings);
    let mut out = Body::held(made(done.body, &done.changes, &[body.scx_held()?])?).with_color(body.color());
    // An authored boundary: later rebuilds keep it.
    out.regularization_protected = true;
    Ok(out)
}

/// A surface body trimmed by a tool: its faces are cut where the tool meets them and the
/// pieces on the side of `keep` are kept. The result's history is over `[body]`.
pub fn trim(body: &Body, tool: &SplitTool, keep: Vec3) -> Result<Body> {
    trim_keep(body, tool, TrimKeep::Side(keep))
}

/// Trim by the complete bounded cutting sheet, keeping the connected regions picked by
/// `keep` (`scx_boolean::trim`). A multi-face sheet has no single global side: `Side` picks its
/// connected region, as it does for a tool of several sketch curves. The result's history is
/// over `[body]`.
///
/// The tool may be a solid (main's #34048): the surface is cut where the solid's boundary meets
/// it, and `Side` keeps every region on the side of the solid its point is on, inside the material
/// or outside it, while `Regions` picks regions as for a sheet. `body` holds no material either
/// way: a surface that closes on itself comes emptied ([`crate::as_surface`]).
pub fn trim_sheet_keep(body: &Body, sheet: &Body, keep: TrimKeep) -> Result<Body> {
    sheet_trim(body, sheet, keep)?.map_err(|uncut| {
        if sheet.is_surface() {
            trim_error("trim sheet", &BooleanError::Refused(BooleanRefusal::Trim(uncut)))
        } else {
            KernelError::Invalid(
                "the cutting solid does not part this surface: the surface lies wholly inside or outside it, or only touches it".into(),
            )
        }
    })
}

/// scx's answer that the tool separates no region of the sheet, where `e` is one: it misses it or
/// ends inside a face ([`TrimRefusal::DoesNotCut`]), or only touches it
/// ([`TrimRefusal::OnlyTouches`], PF6582).
fn uncut(e: &BooleanError) -> Option<TrimRefusal> {
    match e {
        BooleanError::Refused(BooleanRefusal::Trim(why @ (TrimRefusal::DoesNotCut | TrimRefusal::OnlyTouches))) => Some(*why),
        _ => None,
    }
}

/// [`trim_sheet_keep`]'s trim; the inner error where the sheet separates no region of `body`
/// ([`uncut`]). A point to keep on the cut is refused as invalid input, in words that say what
/// to do.
fn sheet_trim(body: &Body, sheet: &Body, keep: TrimKeep) -> Result<std::result::Result<Body, TrimRefusal>> {
    body.require_brep("trim")?;
    sheet.require_brep("a trim tool")?;
    check_keep(&keep)?;
    if std::ptr::eq(body, sheet) {
        return Err(KernelError::Invalid("a surface cannot trim itself".into()));
    }
    if !body.is_surface() {
        return Err(KernelError::Invalid("a trim by a whole body takes a surface body to trim".into()));
    }
    if !sheet.is_surface() {
        // The solid's boundary cuts as the closed surface it is.
        let boundary = crate::surfaces::as_surface(sheet)?;
        let TrimKeep::Side(side) = keep else { return sheet_trim(body, &boundary, keep) };
        let Some(points) = regions_beside_solid(body, sheet, &boundary, side)? else { return Ok(Err(TrimRefusal::DoesNotCut)) };
        return sheet_trim(body, &boundary, TrimKeep::Regions(&points));
    }
    let points: Vec<Point3> = keep.points().iter().map(|p| xp(*p)).collect();
    let (target, tool) = (body.scx()?, sheet.scx()?);
    match with_cx(|cx| scx_boolean::trim(target, tool, &points, cx)) {
        Ok(done) => held(body, done).map(Ok),
        Err(e) => uncut(&e).map(Err).ok_or_else(|| trim_error("trim sheet", &e)),
    }
}

/// A point inside each region `boundary` (the boundary of the solid `tool`) parts `body` into that
/// lies on the side of `tool` that `side` is on. `None` where it parts `body` into no regions, or
/// all of them lie there: then the trim would change nothing.
fn regions_beside_solid(body: &Body, tool: &Body, boundary: &Body, side: Vec3) -> Result<Option<Vec<Vec3>>> {
    let inside = match tool.classify_point(side)? {
        PointClass::Inside => true,
        PointClass::Outside => false,
        PointClass::OnBoundary => {
            return Err(KernelError::Invalid(
                "a point to keep is on the solid's boundary: pick a point inside the solid to keep the surface inside it, or outside it to keep the rest"
                    .into(),
            ));
        }
    };
    let Some(regions) = split_sheet_where_it_cuts(body, boundary)? else { return Ok(None) };
    let mut kept = Vec::new();
    for region in &regions {
        // Its faces tell its side; one on the solid's boundary tells nothing.
        let mut told: Option<(bool, Vec3)> = None;
        for face in 0..region.face_count() {
            let p = region.point_inside_face(face)?;
            let within = match tool.classify_point(p)? {
                PointClass::Inside => true,
                PointClass::Outside => false,
                PointClass::OnBoundary => continue,
            };
            if told.is_some_and(|(was, _)| was != within) {
                return Err(KernelError::Invalid(
                    "a part of the surface runs both inside and outside the solid: the solid did not cut it where it crosses the solid's boundary"
                        .into(),
                ));
            }
            told.get_or_insert((within, p));
        }
        let Some((within, p)) = told else {
            return Err(KernelError::Invalid(
                "a part of the surface lies on the solid's boundary, so its side can't be told: pick the parts to keep with a list of points instead"
                    .into(),
            ));
        };
        if within == inside {
            kept.push(p);
        }
    }
    if kept.is_empty() {
        return Err(KernelError::Invalid("no part of the surface lies on that side of the solid".into()));
    }
    Ok((kept.len() < regions.len()).then_some(kept))
}

/// A trim's refusal in the user's words; anything else as scx's failure.
pub(crate) fn trim_error(stage: &str, e: &BooleanError) -> KernelError {
    match e {
        BooleanError::Refused(BooleanRefusal::Trim(TrimRefusal::DoesNotCut)) => KernelError::Invalid("the tool does not cut the surface".into()),
        BooleanError::Refused(BooleanRefusal::Trim(TrimRefusal::OnlyTouches)) => {
            KernelError::Invalid("the tool only touches the surface and does not cut it".into())
        }
        // PF6582: how far the tool goes past the surface beside a line they share is not proved.
        BooleanError::Unsupported(BooleanUnsupported::TouchDepth { at, .. }) => {
            let at = solidcraft_kernel_api::location::FailureLocation { point: Some([at.x, at.y, at.z]), ..Default::default() };
            crate::scx::ops::boolean::boolean_error(stage, e).at(at)
        }
        BooleanError::Refused(BooleanRefusal::Trim(TrimRefusal::AmbiguousPick(_))) => {
            KernelError::Invalid("a point to keep lies on a cut: pick inside the part to keep".into())
        }
        e => crate::scx::ops::boolean::boolean_error(stage, e),
    }
}

/// A surface body split by the complete bounded surface body `sheet` into its connected regions,
/// each region its own body (`scx_boolean::split_sheet`): the faces are cut where the sheet's
/// faces meet them, as they are and never extended, as [`trim_sheet_keep`] cuts them. Every
/// region is kept, so together the parts are the whole of `body`. `None` when the sheet
/// separates no region of `body` (it misses it, only touches it, or ends inside a face). Each
/// part's history is over `[body]`, each face the face of `body` it is a piece of. `body` may be
/// closed: a closed sheet splits into open regions the same way, so the caller decides that
/// `body` is a surface.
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
    let (target, tool) = (body.scx()?, sheet.scx()?);
    let parts = match with_cx(|cx| scx_boolean::split_sheet(target, tool, cx)) {
        Ok(parts) => parts,
        Err(e) if uncut(&e).is_some() => return Ok(None),
        Err(e) => return Err(trim_error("split sheet", &e)),
    };
    parts.into_iter().map(|done| held(body, done)).collect::<Result<Vec<_>>>().map(Some)
}

/// A surface body trimmed by a tool, keeping what `keep` says. Each kept face is the face it is
/// a piece of (its history is over `[body]`).
///
/// The body is split where the tool meets it ([`crate::splitface::split_if_crossed`]), each piece's side
/// read at a point inside it ([`face_sides`]), and the pieces not kept are taken away
/// ([`crate::surfaces::faces_taken_away`]); both carry their history, so the kept faces are the body's own, cut.
///
/// [`TrimKeep::CutOff`] keeps its regions as [`TrimKeep::Regions`] does: scx has no continuation of a
/// bounded tool face to the walls beside it, so such a wall comes back whole and the caller, who
/// checks how far the result reaches, refuses it.
pub fn trim_keep(body: &Body, tool: &SplitTool, keep: TrimKeep) -> Result<Body> {
    trim_keep_if_crossed(body, tool, keep)?.ok_or_else(crate::splitface::misses_the_faces)
}

/// [`trim_keep`], `None` where the tool misses the whole body instead of that refusal (#32938: a
/// caller that goes on with the body as it is reads the miss here, not in the refusal's words);
/// a tool that stops inside the body, and every other failure, is still an error, told by kind
/// ([`CutFailed`]).
pub(crate) fn trim_keep_if_crossed(body: &Body, tool: &SplitTool, keep: TrimKeep) -> std::result::Result<Option<Body>, CutFailed> {
    body.require_brep("trim")?;
    check_keep(&keep)?;
    let all: Vec<usize> = (0..body.face_count()).collect();
    let Some((split, _)) = crate::splitface::split_if_crossed(body, &all, tool)? else { return Ok(None) };
    Ok(Some(keep_pieces(body, &split, tool, keep)?))
}

/// What `keep` says of `split`, `body` split where `tool` meets it ([`trim_keep`]): the side of
/// one point, or the regions of the faces nearest the points.
fn keep_pieces(body: &Body, split: &Body, tool: &SplitTool, keep: TrimKeep) -> Result<Body> {
    let kept: Vec<bool> = match keep {
        TrimKeep::Side(p) if crate::splitface::field_count(tool)? == 1 => side_kept(body, split, tool, p)?,
        _ => {
            let picked = nearest_faces(split, keep.points())?;
            let (region, count) = crate::splitface::regions(split, tool)?;
            regions_kept(&region, count, &picked)
        }
    };
    split_less(body, split, &dropped_of(&kept)?)
}

/// A stop's failure as the kernel's.
fn stop_error(name: &str, e: StopError) -> KernelError {
    match &e.cause {
        StopCause::Cancelled => KernelError::Failed(format!("{name}: cancelled")),
        StopCause::Imprint { cause, .. } => crate::scx::ops::boolean::boolean_error(name, cause),
        // A body that stops only part of the walls: the walls beside it run on past it, which
        // scx does not split the walls for yet (its kind is `Unsupported`).
        StopCause::PartialShadow(_) => KernelError::Invalid(format!(
            "not supported yet: {name}: a body stops only part of the walls, so the walls beside it would run on past it ({e})"
        )),
        // scx's other gaps here (`Unsupported`): told as such, never as the input's fault.
        StopCause::SideUndecided(_) | StopCause::CutsOriginal { .. } | StopCause::NoFoot(_) => {
            KernelError::Invalid(format!("not supported yet: {name}: {e}"))
        }
        StopCause::Direction | StopCause::NoStart | StopCause::NotAStartEdge(_) | StopCause::StartNotBehind(_) | StopCause::NotOfExtension => {
            KernelError::Invalid(format!("{name}: {e}"))
        }
        _ => KernelError::Failed(format!("{name}: {e}")),
    }
}

/// The boundary edges of `b`: its open edges, as scx's stitch finds them (used by one face).
fn boundary_edges(b: &scx_brep::Brep) -> impl Iterator<Item = scx_brep::Edge<'_>> {
    scx_stitch::open_edges(b).into_iter().filter_map(|e| b.edge(e))
}

/// The middle of edge `e`, half-way along its interval.
fn edge_middle(e: scx_brep::Edge<'_>) -> Option<Vec3> {
    match e.shape() {
        EdgeShape::Curve { curve, interval } => Some(v3(curve.point(0.5 * (interval.min() + interval.max())))),
        EdgeShape::Collapsed => None,
    }
}

/// The walls of a surface extrude (`walls`, swept along `along`) cut where they first run into
/// `bodies` (`scx_boolean::stop::stop_at_bodies`): each body's faces exactly as they are, bounded
/// where they end and never extended, imprinted on the walls in turn. The pieces kept are those
/// joined to the walls' start, without crossing an edge a body cut: `starts` are corners of the
/// walls at their start, one on each chain; the start edges are the walls' boundary edges at the
/// starts' level along `along`. Mesh bodies and bodies apart from the walls cut nothing.
///
/// The second value is whether any body cut the walls; where none did they come back whole.
/// Each kept face is the face of `walls` it is a piece of: the history is over `[walls]`, as
/// [`trim_keep`]'s.
pub fn stop_at_bodies(walls: &Body, bodies: &[&Body], starts: &[Vec3], along: Vec3) -> Result<(Body, bool)> {
    const NAME: &str = "the imprint of the bodies in the walls' way";
    let _span = solidcraft_profile::span("kernel", "stop_at_bodies");
    walls.require_brep("trim")?;
    check_keep(&TrimKeep::Regions(starts))?;
    let mut tools = Vec::new();
    for b in bodies {
        if b.is_mesh() || crate::apart(walls, b)? {
            continue;
        }
        tools.push(b.scx()?);
    }
    if tools.is_empty() {
        return Ok((walls.clone(), false));
    }
    let unit = along.normalized().ok_or_else(|| KernelError::Invalid("the walls' direction must be a nonzero vector".into()))?;
    let w = walls.scx()?;
    // The start edges: boundary edges at the starts' level along the walls.
    let level = starts.iter().map(|s| s.dot(unit)).fold(f64::INFINITY, f64::min);
    let tol = (walls.size() * 1e-6).max(walls.tolerance());
    let at_level = |p: Vec3| (p.dot(unit) - level).abs() <= tol;
    let edges: Vec<EdgeId> = boundary_edges(w)
        .filter(|e| {
            let ends = [e.start(), e.end()].map(|v| v3(v.point()));
            ends.iter().all(|p| at_level(*p)) && edge_middle(*e).is_some_and(at_level)
        })
        .map(|e| e.id())
        .collect();
    let start = Start { edges: &edges, along: XVec3::new(along.x, along.y, along.z) };
    match with_cx(|cx| scx_boolean::stop::stop_at_bodies(w, start, Reach::Walls, &tools, cx)).map_err(|e| stop_error(NAME, e))? {
        Stop::Clear { .. } => Ok((walls.clone(), false)),
        Stop::Stopped(done) => Ok((held(walls, *done)?, true)),
    }
}

/// The refusal of an extension part of which never meets the body it would stop at.
pub(crate) fn never_meets() -> KernelError {
    KernelError::Invalid("part of the extension never meets the body it would extend up to".into())
}

/// `long`, the surface body `original` extended past some of its edges, cut where it first runs
/// into `target` (`scx_boolean::stop::stop_extension`): the target's faces exactly as they are,
/// never extended. The pieces kept are those joined to `inside`, points inside the original's
/// faces. `None` for an extension part of which never meets the target ([`never_meets`] words
/// it); one that runs on past a side of it is refused. The history is over `[long]`, as
/// [`stop_at_bodies`]'s.
pub(crate) fn stop_extension(long: &Body, original: &Body, inside: &[Vec3], target: &Body) -> Result<Option<Body>> {
    const NAME: &str = "the imprint of the body the surface extends up to";
    let _span = solidcraft_profile::span("kernel", "stop_extension");
    if target.is_mesh() {
        return Err(KernelError::Invalid("not supported yet: extending a surface up to a mesh body (pick a solid or surface body)".into()));
    }
    if crate::apart(long, target)? {
        return Ok(None);
    }
    let tol = (long.size() * 1e-6).max(long.tolerance());
    let seeds = seeds_of(long, inside, tol)?;
    // The far edges: the edges of `long` one face uses with neither end on the original (its far
    // end, or a piece of it), as the pin's ops `far_edges` takes every edge of one use. A far
    // end shrunk to a point under the resolution (a law strip built just short of its fold) is
    // a collapsed edge, still far: `boundary_edges` leaves it out. A side the extension carried
    // along runs from a corner of the original, so it is no far edge: the piece of it the stop
    // keeps is the extension's side.
    let l = long.scx()?;
    let mut far = Vec::new();
    for e in l.edges().filter(|e| e.fins().len() == 1) {
        let mut on = false;
        for end in [e.start().point(), e.end().point()] {
            let end = v3(end);
            for f in 0..original.face_count() {
                if original.point_lies_on_face(f, end, tol)?.is_some() {
                    on = true;
                    break;
                }
            }
        }
        if !on {
            far.push(e.id());
        }
    }
    let (o, t) = (original.scx()?, target.scx()?);
    match with_cx(|cx| scx_boolean::stop::stop_extension(l, o, &seeds, &far, None, t, cx)).map_err(|e| stop_error(NAME, e))? {
        Stop::Clear { .. } => Ok(None),
        Stop::Stopped(done) => held(long, *done).map(Some),
    }
}

/// Whether `target`, as it is, parts the surface body `surface`: it runs through it, rather than
/// ending on it or touching it. `false` where `target` is a mesh or lies apart from it.
pub(crate) fn crosses_body_interior(surface: &Body, target: &Body) -> Result<bool> {
    let _span = solidcraft_profile::span("kernel", "crosses_body_interior");
    if target.is_mesh() || crate::apart(surface, target)? {
        return Ok(false);
    }
    let sheet;
    let boundary = if target.is_surface() {
        target
    } else {
        sheet = crate::surfaces::as_surface(target)?;
        &sheet
    };
    Ok(split_sheet_where_it_cuts(surface, boundary)?.is_some_and(|parts| parts.len() > surface.shell_count()))
}

/// The seeds of an extension's stop: the faces of `long` the points `inside` lie on (within
/// `tol`).
fn seeds_of(long: &Body, inside: &[Vec3], tol: f64) -> Result<Vec<FaceId>> {
    let mut seeds: Vec<FaceId> = Vec::new();
    for p in inside {
        for f in 0..long.face_count() {
            if long.point_lies_on_face(f, *p, tol)?.is_some() {
                let id = long.face_id(f)?;
                if !seeds.contains(&id) {
                    seeds.push(id);
                }
            }
        }
    }
    Ok(seeds)
}

/// The faces of `target` (by index, least first) that `long`, the surface body `original`
/// extended past some of its edges, first meets, as [`stop_extension`] cuts it
/// (`scx_boolean::stop::faces_met_first`, the pin's ops `stop::faces_met_first`, #31077): those
/// the kept extension lies before, not a side it runs along or a far side it runs on past, each
/// with points along where the extension meets it. `inside` are points inside the original's
/// faces. Empty where the target is a mesh body, lies apart from the extension, or is met from in
/// front nowhere.
pub(crate) fn faces_met_first(long: &Body, original: &Body, inside: &[Vec3], target: &Body) -> Result<Vec<(usize, Vec<Vec3>)>> {
    const NAME: &str = "the faces of the body the extension first meets";
    let _span = solidcraft_profile::span("kernel", "faces_met_first");
    if target.is_mesh() || crate::apart(long, target)? {
        return Ok(Vec::new());
    }
    let points: Vec<_> = inside.iter().map(|p| crate::scx::point([p.x, p.y, p.z])).collect();
    let (l, o, t) = (long.scx()?, original.scx()?, target.scx()?);
    let met = with_cx(|cx| scx_boolean::stop::faces_met_first(l, o, &points, t, cx)).map_err(|e| stop_error(NAME, e))?;
    let mut out = Vec::with_capacity(met.faces.len());
    for m in met.faces {
        let face = target.face_index(m.face).ok_or_else(|| KernelError::Failed(format!("{NAME}: a face met is not the body's")))?;
        out.push((face, m.points.iter().map(|p| v3(*p)).collect()));
    }
    out.sort_by_key(|(f, _)| *f);
    Ok(out)
}

/// What an extrude To Next found ([`extrude_to_next`]). Bodies are named by their position in
/// the bodies given.
#[derive(Clone, Debug)]
pub enum ToNextEnd {
    /// Every part of the profile ends at the first face it meets: the kept solid, the bodies its
    /// ends lie on, and whether it started inside their material (and ends where it leaves it).
    Stopped {
        /// The kept solid; its history is over `[prism, bodies…]`.
        body: Box<Body>,
        /// The bodies the ends lie on, least first.
        hit: Vec<usize>,
        /// The profile started inside the bodies' material.
        inside: bool,
    },
    /// Part of the profile meets no body: `near` lies on the far end of that part.
    Missed {
        /// A point on the far end of the part that meets nothing.
        near: Vec3,
    },
    /// Part of the profile runs on past the side of body `body`, beyond its face `face`, which
    /// faces away from the start somewhere.
    RunsOnPast {
        /// The body.
        body: usize,
        /// Its face.
        face: usize,
    },
    /// Whether face `face` of body `body` faces the start all over is not proved.
    Unproved {
        /// The body.
        body: usize,
        /// Its face.
        face: usize,
    },
    /// Part of the profile starts inside a body and part outside.
    Mixed,
    /// No solid body lies in the prism's way.
    NoBody,
}

/// A solid extrude To Next: the straight prism `prism`, run along `along` from its start cap past
/// every body, cut where each part of it first meets the material of `bodies`, or, where it starts
/// inside it, where it leaves it. Mesh bodies and bodies apart from the prism stop nothing. The
/// kept solid's faces are each the prism's face or the body's face it is a piece of: its history is
/// over `[prism, bodies…]`.
pub fn extrude_to_next(prism: &Body, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    use scx_prismatic::{FeatureError, NextFace, UpToCause};
    const NAME: &str = "the extrude To Next";
    let _span = solidcraft_profile::span("kernel", "extrude_to_next");
    prism.require_brep("extrude To Next")?;
    if !(along.is_finite() && along.dot(along) > 0.0) {
        return Err(KernelError::Invalid("the extrude To Next's direction must be a nonzero vector".into()));
    }
    // The bodies that can stop it, by their position in `bodies`: mesh bodies and bodies apart
    // from the prism stop nothing.
    let mut given = Vec::new();
    for (j, b) in bodies.iter().enumerate() {
        if !(b.is_mesh() || crate::apart(prism, b)?) {
            given.push(j);
        }
    }
    if given.is_empty() {
        return Ok(ToNextEnd::NoBody);
    }
    let from = prism.scx_held()?;
    let held: Vec<&crate::scx::ScxBody> = given
        .iter()
        .map(|&j| bodies.get(j).ok_or_else(|| KernelError::Internal(format!("{NAME}: no body {j}"))).and_then(|b| b.scx_held()))
        .collect::<Result<_>>()?;
    let breps: Vec<&scx_brep::Brep> = held.iter().map(|h| &*h.body).collect();
    // scx's body `k` is `bodies[given[k]]`.
    let body_of = |k: usize| given.get(k).copied().ok_or_else(|| KernelError::Internal(format!("{NAME}: no body {k}")));
    let face_of = |k: usize, f: FaceId| -> Result<(usize, usize)> {
        let face =
            held.get(k).and_then(|h| h.ids().face_index(f)).ok_or_else(|| KernelError::Internal(format!("{NAME}: no face {f:?} of body {k}")))?;
        Ok((body_of(k)?, face))
    };
    let dir = XVec3::new(along.x, along.y, along.z);
    // The prism's caps are square to its way: the sketch's plane and the same plane carried along it.
    let found = with_cx(|cx| {
        let ends = scx_prismatic::PrismEnds::square(&from.body, dir, cx)?;
        scx_prismatic::prism_to_next(&from.body, &ends, dir, &breps, cx)
    });
    let next = match found {
        Ok(next) => next,
        Err(FeatureError::Op { cause, .. }) => {
            return match cause {
                UpToCause::NothingWithin => Ok(ToNextEnd::NoBody),
                UpToCause::PartlyClear { near } => Ok(ToNextEnd::Missed { near: Vec3::new(near.x, near.y, near.z) }),
                UpToCause::RunsOnPast { body, face } => face_of(body, face).map(|(body, face)| ToNextEnd::RunsOnPast { body, face }),
                UpToCause::Unproved { body, face } => face_of(body, face).map(|(body, face)| ToNextEnd::Unproved { body, face }),
                UpToCause::Mixed => Ok(ToNextEnd::Mixed),
                UpToCause::Cancelled => Err(crate::watch::cancelled_error("extrude To Next")),
                UpToCause::Boolean(e) => Err(crate::scx::ops::boolean::boolean_error(NAME, &e)),
                UpToCause::Direction
                | UpToCause::NoStops
                | UpToCause::TooManyBodies(_)
                | UpToCause::NoStartCap
                | UpToCause::NoFarCap
                | UpToCause::NotOfPrism
                | UpToCause::StartIsFar { .. }
                | UpToCause::Reach(_) => Err(KernelError::Invalid(format!("{NAME}: {cause:?}"))),
                other => Err(KernelError::Failed(format!("{NAME}: {other:?}"))),
            };
        }
        Err(e) => return Err(KernelError::Failed(format!("{NAME}: {e}"))),
    };
    let hit = next.hit.iter().map(|&k| body_of(k)).collect::<Result<Vec<_>>>()?;
    // Every face of the kept solid is a piece of the prism's or of a body's (scx's `from`).
    if next.from.values().any(|f| matches!(f, NextFace::Body { body, .. } if *body >= given.len())) {
        return Err(KernelError::Internal(format!("{NAME}: a face of a body not given")));
    }
    // The history over `[prism, bodies…]`: scx names `bodies[given[k]]` as operand k + 1.
    let mut kept = crate::scx::ScxBody::hold(next.kept.body.into_body());
    let ops: Vec<&crate::scx::ScxBody> = std::iter::once(from).chain(held.iter().copied()).collect();
    let mut history = crate::scx::history::of(&kept, &next.kept.changes, &ops);
    let renumber = |operand: &mut usize| {
        if let Some(&j) = operand.checked_sub(1).and_then(|k| given.get(k)) {
            *operand = j + 1;
        }
    };
    for (_, prov) in &mut history.faces {
        for o in &mut prov.origins {
            if let solidcraft_kernel_api::history::FaceOrigin::Face { operand, .. }
            | solidcraft_kernel_api::history::FaceOrigin::Edge { operand, .. }
            | solidcraft_kernel_api::history::FaceOrigin::Offset { operand, .. } = o
            {
                renumber(operand);
            }
        }
    }
    for (_, origins) in &mut history.edges {
        for o in origins {
            renumber_edge(o, &renumber);
        }
    }
    history.operands = 1 + bodies.len();
    kept.history = Some(history);
    let body = Body::held(crate::scx::held(kept)).with_color(prism.color());
    Ok(ToNextEnd::Stopped { body: Box::new(body), hit, inside: next.inside })
}

/// A straight wall run To Next: the solid between the planes of `wall`, cut where each part of it
/// first meets the material of `bodies` ([`extrude_to_next`]). With `draft`, a neutral plane, a pull
/// and an angle, its two long sides lean first; sides that meet before the travel ends close the
/// wall in an edge there. Its start may be oblique to the travel, so which faces are its ends has
/// to be handed on as faces, never told by an angle: scx takes them by direction only.
///
/// Returns the wall before it is cut, what each of its faces is, and what it found.
///
/// # Errors
/// Always [`KernelError::Unported`] until scx takes the prism's ends as faces (row PF11633).
pub fn wall_to_next(
    _wall: &solidcraft_math::plane_geom::WallPlanes,
    _draft: Option<(&Plane, Vec3, f64)>,
    _bodies: &[&Body],
) -> Result<(Body, Vec<solidcraft_math::plane_geom::WallFace>, ToNextEnd)> {
    Err(crate::route::unported(
        crate::scx::gaps::Gap::Helper,
        "a rib or web along a picked direction to the next face: give it a depth, or a direction the sketch gives (PF11633)",
    ))
}

/// `o` with its operands renumbered by `renumber` (a face's or an edge's, and both sides' of a
/// meeting).
fn renumber_edge(o: &mut solidcraft_kernel_api::history::EdgeOrigin, renumber: &impl Fn(&mut usize)) {
    use solidcraft_kernel_api::history::{EdgeOrigin, FaceOrigin, Side};
    let side = |s: &Side| {
        let origins = s.origins().iter().map(|f| {
            let mut f = *f;
            if let FaceOrigin::Face { operand, .. } | FaceOrigin::Edge { operand, .. } | FaceOrigin::Offset { operand, .. } = &mut f {
                renumber(operand);
            }
            f
        });
        Side::new(origins)
    };
    match o {
        EdgeOrigin::Edge { operand, .. } => renumber(operand),
        EdgeOrigin::Meet { a, b } => {
            if let (Some(a), Some(b)) = (side(a), side(b)) {
                *o = EdgeOrigin::meet(a, b);
            }
        }
    }
}

/// `long`, the surface body `original` extended past straight edges of planes all one way,
/// `along`, cut where it first runs into `target` (`scx_boolean::stop::stop_at_bodies` with
/// [`Reach::Extension`]: the generators run one way, so the side of each cut is proved). A
/// natural extension grows the original's faces in place, so no face of `long` is the
/// original's alone for [`stop_extension`] to keep; the stop starts instead from `long`'s
/// boundary edges farthest back along `along`, which the extension did not cross. `None` for an
/// extension part of which never meets the target, and where only a corner lies farthest back.
/// The history is over `[long]`.
pub(crate) fn stop_extension_along(long: &Body, original: &Body, target: &Body, along: Vec3) -> Result<Option<Body>> {
    const NAME: &str = "the imprint of the body the surface extends up to";
    let _span = solidcraft_profile::span("kernel", "stop_extension_along");
    if target.is_mesh() {
        return Err(KernelError::Invalid("not supported yet: extending a surface up to a mesh body (pick a solid or surface body)".into()));
    }
    if crate::apart(long, target)? {
        return Ok(None);
    }
    let unit = along.normalized().ok_or_else(|| KernelError::Invalid("the extension's direction must be a nonzero vector".into()))?;
    let l = long.scx()?;
    let tol = (long.size() * 1e-6).max(long.tolerance());
    let ends = |e: &scx_brep::Edge<'_>| [e.start(), e.end()].map(|v| v3(v.point()).dot(unit));
    let level = boundary_edges(l).flat_map(|e| ends(&e)).fold(f64::INFINITY, f64::min);
    let edges: Vec<EdgeId> = boundary_edges(l)
        .filter(|e| ends(e).iter().all(|d| (d - level).abs() <= tol) && edge_middle(*e).is_some_and(|m| (m.dot(unit) - level).abs() <= tol))
        .map(|e| e.id())
        .collect();
    // A corner is farthest back (a slanted side extended): no edge for the stop to start from. The
    // caller asks which faces the extension meets first and stops it on those, checked.
    if edges.is_empty() {
        return Ok(None);
    }
    let start = Start { edges: &edges, along: XVec3::new(unit.x, unit.y, unit.z) };
    let (o, t) = (original.scx()?, target.scx()?);
    match with_cx(|cx| scx_boolean::stop::stop_at_bodies(l, start, Reach::Extension { original: o }, &[t], cx)).map_err(|e| stop_error(NAME, e))? {
        Stop::Clear { .. } => Ok(None),
        Stop::Stopped(done) => held(long, *done).map(Some),
    }
}

/// A surface body trimmed along sketch curves (chains of segments in `plane`) dropped square
/// onto it (`scx_boolean::trim_by_dropped_curves`): each point of a curve goes to its foot on a
/// face's surface, wherever the sketch lies, and each chain cuts the faces it bounds a region
/// on; a chain that bounds no region on any face is refused, never left out. Dropped curves have
/// no one side, so every point of `keep` picks the region of the face nearest it, as it does for
/// a tool of several sketch curves. Each kept face is the face it is a piece of (the result's
/// history is over `[body]`).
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
    let chains: Vec<Vec<Cut>> = curves
        .iter()
        .map(|chain| chain.iter().map(|s| crate::splitface::seg_piece(plane, s).map(|p| Cut::over(p.curve, p.span))).collect::<Result<Vec<_>>>())
        .collect::<Result<_>>()?;
    trim_dropped_curves(body, &chains, keep.points(), dropped_refusal)
}

/// `body` cut along `chains` of 3D curves (each a list of curves that together bound something)
/// dropped square onto its faces, keeping the regions of the faces nearest `points`
/// (`scx_boolean::trim_by_dropped_curves`): the core of [`trim_dropped_keep`], and how Match
/// carries a face's holes and side trims onto the surface it rebuilds. A refusal of the cut is
/// worded by `refusal`. The cut lines are an authored boundary, which later rebuilds keep. Each
/// kept face is the face it is a piece of (history over `[body]`).
pub(crate) fn trim_dropped_curves(body: &Body, chains: &[Vec<Cut>], points: &[Vec3], refusal: fn(BooleanError) -> KernelError) -> Result<Body> {
    let points: Vec<Point3> = points.iter().map(|p| xp(*p)).collect();
    let target = body.scx()?;
    let done = with_cx(|cx| scx_boolean::trim_by_dropped_curves(target, chains, &points, cx)).map_err(refusal)?;
    held(body, done)
}

/// A dropped-curve trim's refusal in the user's words: curves that divide no face, and what scx
/// refuses with a reason of its own; anything else as scx's failure.
fn dropped_refusal(e: BooleanError) -> KernelError {
    match &e {
        BooleanError::Refused(BooleanRefusal::Dropped(DroppedRefusal::DoesNotCut(_))) => KernelError::Invalid(
            "a sketch curve, projected along the surface's normal, doesn't divide the surface: each curve must close, reach the surface's edges or end on another curve"
                .into(),
        ),
        BooleanError::Refused(BooleanRefusal::Dropped(_)) => KernelError::Invalid(e.to_string()),
        _ => trim_error("trim", &e),
    }
}

/// The side of the tool each face of `body` (in its face order) lies on: the tool's field at a
/// point inside the face. Once the tool has cut the body each piece lies on one side, so one
/// such point says which.
fn face_sides(body: &Body, side: &ToolSide) -> Result<Vec<f64>> {
    let points = crate::splitface::inner_points(body)?;
    let sides: Vec<f64> = points.iter().map(|p| p.map_or(f64::NAN, |p| side.at(p))).collect();
    if sides.iter().any(|x| !x.is_finite()) {
        return Err(KernelError::Failed("trim: the side of a piece can't be told".into()));
    }
    Ok(sides)
}

/// For each point, the face of `body` nearest it, by each face's exact distance (the lower face
/// of two equally near). Only the faces whose box is within the reach asked of the point are
/// measured, so the reach is the point's distance to the far corner of the body's box (past which
/// no face lies), with room to spare. A fixed reach would leave a far point measured to some faces
/// only, the nearest of those perhaps not the nearest face.
fn nearest_faces(body: &Body, at: &[Vec3]) -> Result<Vec<usize>> {
    let no_face = || KernelError::Invalid("no face there".into());
    let bounds = body.exact_bounds()?;
    at.iter()
        .map(|p| {
            let far = |p: f64, min: f64, max: f64| (p - min).abs().max((max - p).abs());
            let corner = Vec3::new(far(p.x, bounds.min.x, bounds.max.x), far(p.y, bounds.min.y, bounds.max.y), far(p.z, bounds.min.z, bounds.max.z));
            let reach = corner.len() + body.size().max(1.0);
            if !reach.is_finite() {
                return Err(no_face());
            }
            let measured = body.face_distances_near(*p, reach)?;
            measured.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).map(|(face, _)| face).ok_or_else(no_face)
        })
        .collect()
}

/// For each face of `split` (`body` cut by `tool`, a tool of one field), whether it lies on the
/// side of the tool `p` is on. A curve that crosses itself has no one side over a whole piece: the
/// piece below a loop lies left of the loop's foot and right of the arm beside it. So the piece `p`
/// itself lies on is kept whatever its own inner point says: what is picked to keep never goes.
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
    let mut kept: Vec<bool> = face_sides(split, &side)?.into_iter().map(|x| (x >= 0.0) == (want >= 0.0)).collect();
    // (a point on two pieces is on the cut between them, and tells neither)
    if let [(on, _)] = split.faces_within(p, touch_of(split))?.as_slice()
        && let Some(kept) = kept.get_mut(*on)
    {
        *kept = true;
    }
    Ok(kept)
}

/// For `p` on a piece of `split`, whether each face lies in a region on the same side of the cut
/// as that piece's, each region's side read on its faces beside the cut's edges. `None` for a
/// point off the sheet, or where a region's side can't be told: the side of the point says then.
fn piece_kept(split: &Body, tool: &SplitTool, side: &ToolSide, p: Vec3) -> Result<Option<Vec<bool>>> {
    let (region, count) = crate::splitface::regions(split, tool)?;
    if count < 2 {
        return Ok(None);
    }
    // The nearest of the faces the point is on, the lower of two equally near.
    let on = split.faces_within(p, touch_of(split))?;
    let Some(at) = on.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).map(|(f, _)| f) else { return Ok(None) };
    // A step off a cut's edge, and how near its face a point there must be to be on it.
    let step = split.size() * 1e-3;
    let near = step * 0.1;
    let record = crate::blend::Faces::of(split)?;
    let mut vote = vec![0_i32; count];
    for e in 0..record.edge_count() {
        let faces: Vec<usize> = record.faces_of(e).into_iter().map(|f| f as usize).collect();
        let Some(first) = faces.first().and_then(|f| region.get(*f)) else { continue };
        // The cut runs along the edges between faces of different regions.
        if faces.iter().all(|f| region.get(*f) == Some(first)) {
            continue;
        }
        let Some((curve, [t0, t1])) = record.curve(e) else { continue };
        let middle = t0 + (t1 - t0) * 0.5;
        let p = curve.point(middle);
        let p = Vec3::new(p.x, p.y, p.z);
        let Some(along) = crate::blend::curve_derivative(curve, middle) else { continue };
        for f in faces {
            let (surface, _) = SurfaceEval::of(split, f).map_err(|err| KernelError::Failed(format!("trim: face {f}'s surface: {err}")))?;
            let Some(beside) = points_beside(&surface, p, along, step) else { continue };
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

/// The points of `surface` a `step` to each side of a curve on it that passes `p` along `tangent`,
/// square to it: the step is taken in the tangent plane and brought back onto the surface. `None`
/// where the curve or the surface has no direction there.
fn points_beside(surface: &SurfaceEval, p: Vec3, tangent: Vec3, step: f64) -> Option<[Vec3; 2]> {
    let uv = surface.project(p, None, f64::INFINITY)?;
    let (_, su, sv) = surface.derivs(uv[0], uv[1])?;
    let across = su.cross(sv).cross(tangent).normalized()? * step;
    let back = |q: Vec3| surface.point(surface.project(q, Some(uv), f64::INFINITY)?);
    Some([back(p + across)?, back(p - across)?])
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

/// `split` (`body` cut, its history over `[body]`) less the faces `dropped`: the kept pieces are
/// the split's own, so its history carries them back to `body`.
fn split_less(body: &Body, split: &Body, dropped: &[usize]) -> Result<Body> {
    if dropped.is_empty() {
        return Ok(split.clone());
    }
    // The split's lines are the trim's cut, which the pieces kept do not keep.
    let trimmed = crate::surfaces::faces_taken_away(split, dropped)?;
    let composed = match (trimmed.history(), split.history()) {
        (Some(outer), Some(inner)) => outer.clone().substituted(0, inner).ok(),
        _ => None,
    };
    Ok(match composed {
        Some(h) => trimmed.with_history(h, &[body])?,
        None => trimmed.without_history(),
    })
}

/// Whether each piece is kept by `keep` of `cut`, `x` cut by `tool` (the surface of a face,
/// extended): the side of one point, or the regions of the faces the points are on: where `x` has
/// several faces, by each face's exact closest point ([`closest_faces`]); where it has one, the
/// face nearest. A region is parted only where the cut parts the sides ([`Parted::regions`]).
///
/// # Errors
/// Where what is kept hangs on a side that can't be told, a failure with the place.
fn kept_faces(x: &Body, cut: &Parted, tool: &SplitTool, keep: TrimKeep) -> Result<Vec<bool>> {
    let split = &cut.split;
    Ok(match keep {
        TrimKeep::Side(p) => {
            let untold = |s: &PieceSide| matches!(s, PieceSide::Unsure | PieceSide::Both | PieceSide::Apart);
            if cut.sides.iter().any(untold) {
                let all: Vec<bool> = cut.sides.iter().map(untold).collect();
                return Err(cut.untold(&all)?);
            }
            let refused = |why: &str| {
                KernelError::Failed(format!("trim: which side of the other surface {} is on can't be told: {why}", point_text(p))).at(Site::point(p))
            };
            let side = ToolSide::of(tool, x)?;
            let there = side.at(p);
            if !there.is_finite() {
                return Err(refused("the other surface has no one direction at its nearest point"));
            }
            let want = there >= 0.0;
            if side.may_stop_short()? {
                // Past an end of the tool, or on the surface itself, the side of the piece there
                // must be the point's.
                let beyond = side.beside(p).is_none();
                let agrees = match nearest_faces(split, &[p])?.first().and_then(|f| cut.sides.get(*f)) {
                    Some(PieceSide::Ahead) => want,
                    Some(PieceSide::Behind) => !want,
                    _ => !beyond,
                };
                if !agrees
                    && (beyond
                        || crate::distance::point_closest(p, split, crate::distance::Members::Faces(&cut.all()))?
                            .is_none_or(|c| c.distance <= touch_of(x)))
                {
                    return Err(refused("the surface passes round the other one's end there"));
                }
            }
            // A piece on the tool is on neither side: the point inside it says which it is nearer.
            let inner = crate::splitface::inner_points(split)?;
            let mut kept = Vec::with_capacity(cut.sides.len());
            for (face, s) in cut.sides.iter().enumerate() {
                kept.push(match s {
                    PieceSide::Ahead => want,
                    PieceSide::Behind => !want,
                    PieceSide::On | PieceSide::Unsure | PieceSide::Both | PieceSide::Apart => {
                        let near = inner.get(face).copied().flatten().map(|i| side.at(i)).filter(|s| s.is_finite());
                        let Some(near) = near else { return Err(cut.untold(&cut.only(face))?) };
                        (near >= 0.0) == want
                    }
                });
            }
            kept
        }
        TrimKeep::Regions(at) | TrimKeep::CutOff { at, .. } => {
            // The most that may part. A point as near two of these regions picks neither.
            let (least, parts) = cut.regions(true)?;
            let open = cut.joins.values().any(|j| *j == Join::Unsure);
            let picked = if x.face_count() == 1 && !open { nearest_faces(split, at)? } else { closest_faces(split, at, &least)? };
            let least = regions_kept(&least, parts, &picked);
            let (region, count) = cut.regions(false)?;
            let kept = regions_kept(&region, count, &picked);
            // Where the least that may part keeps more, the pick hangs on a join that can't be told.
            let differ: Vec<bool> = kept.iter().zip(&least).map(|(a, b)| a != b).collect();
            if differ.contains(&true) {
                return Err(cut.untold(&differ)?);
            }
            kept
        }
    })
}

/// A stretch of a cut along which the side of the other surface a piece leaves it on was read at
/// places and not proved ([`crate::rigor::Rigor::Fast`]), and the trim's result hangs on it.
#[derive(Clone, Debug)]
pub struct UnprovedSide {
    /// Of the first surface of the two, else of the second.
    pub of_first: bool,
    /// The stretch, in the parameters of the edge the place names.
    pub over: [f64; 2],
    /// The edge, on the surface as cut, and the middle of the stretch.
    pub at: Placed,
    /// Where the cut went through a neck of the surface there, so that what lies past it on the same
    /// side is not kept.
    pub neck_lost: Option<Vec3>,
}

/// A surface cut ([`Parted`]), and what of that is not proved.
struct Reading {
    by: Parted,
    /// By each edge a side of it was read at but not proved along: its index, and the stretch.
    sampled: Sampled,
    /// What the proved sides alone say, where that is less.
    proved: Option<Box<Parted>>,
}

type Sampled = BTreeMap<EdgeId, (usize, [f64; 2])>;

impl Reading {
    /// `split` parted by the tool `side` measures. A tool that runs on without end parts space, so
    /// a piece has one side ([`Parted::by_pieces`]). One that ends somewhere does not, and the
    /// surface may pass round its end: there the sides are the ones the pieces leave each cut on
    /// ([`Parted::by_cuts`]). Under [`crate::rigor::Rigor::Certified`] one of those that is not
    /// proved is not told; else it is taken as read, and kept apart here.
    ///
    /// # Errors
    /// Two pieces proved on different sides of a tool without end that share an edge proved off
    /// it, so that one of them must cross it uncut, with the place.
    fn of(split: Body, side: &ToolSide) -> Result<Reading> {
        if !side.may_stop_short()? {
            return Ok(Reading { by: Parted::by_pieces(split, side)?, sampled: Sampled::new(), proved: None });
        }
        let read = matches!(crate::scx::call_proofs(), scx_brep::op::Proofs::Sample);
        let (by, sampled) = Parted::by_cuts(split, side, read)?;
        let proved = if sampled.is_empty() { None } else { Some(Box::new(Parted::by_cuts(by.split.clone(), side, false)?.0)) };
        Ok(Reading { by, sampled, proved })
    }

    /// [`Parted::parts`]; where it says no by a side that is not proved, that goes to `unproved`.
    fn parts(&self, name: &str, unproved: &mut Vec<UnprovedSide>) -> Result<bool> {
        let parts = self.by.parts()?;
        if !parts && self.proved.as_ref().is_some_and(|p| !matches!(p.parts(), Ok(false))) {
            unproved.extend(self.stretches(name, |_| true)?);
        }
        Ok(parts)
    }

    /// The pieces [`kept_faces`] keeps, each the face of `x` it is a piece of: the history is over `[x]`,
    /// the split's own where every piece is kept. The stretches that hangs on without proof go to `unproved`: none where
    /// the proved sides alone keep the same. A side pick hangs on every side read. A region pick, on
    /// those along the edge of what is kept or joining pieces of it (all, where it is none of them).
    fn keep(&self, x: &Body, tool: &SplitTool, keep: TrimKeep, name: &str, unproved: &mut Vec<UnprovedSide>) -> Result<Body> {
        let kept = kept_faces(x, &self.by, tool, keep)?;
        let body = split_less(x, &self.by.split, &dropped_of(&kept)?)?;
        if let Some(proved) = &self.proved {
            match kept_faces(x, proved, tool, keep) {
                Ok(same) if same == kept => {}
                Err(KernelError::Stopped(why)) => return Err(KernelError::Stopped(why)),
                _ => {
                    let of = |f: usize| kept.get(f).copied().unwrap_or(false);
                    let bounds =
                        |e: EdgeId| self.by.joins.iter().any(|((id, [a, b]), j)| *id == e && (of(*a) != of(*b) || (of(*a) && *j == Join::Joins)));
                    let mut used = match keep {
                        TrimKeep::Side(_) => Vec::new(),
                        TrimKeep::Regions(_) | TrimKeep::CutOff { .. } => self.stretches(name, bounds)?,
                    };
                    if used.is_empty() {
                        used = self.stretches(name, |_| true)?;
                    }
                    let necks = self.necks_lost(&kept)?;
                    for u in &mut used {
                        u.neck_lost = u.at.at.edge.as_ref().and_then(|e| e.index).and_then(|e| necks.get(&e)).copied();
                    }
                    unproved.extend(used);
                }
            }
        }
        Ok(body)
    }

    /// By each edge that ends there (its index), a vertex where a piece kept and one not, on the same
    /// side of the tool, meet and share no edge: the cut came to a border of the surface and left
    /// them nothing more of the neck between them. How narrow that was is not measured.
    fn necks_lost(&self, kept: &[bool]) -> Result<BTreeMap<usize, Vec3>> {
        let split = &self.by.split;
        let Some(ids) = split.ids() else { return Ok(BTreeMap::new()) };
        let mut out = BTreeMap::new();
        for v in split.scx()?.vertices() {
            let mut at: BTreeMap<usize, BTreeSet<EdgeId>> = BTreeMap::new();
            for e in v.edges() {
                for f in e.uses().filter_map(|u| ids.face_index(u.face().id())) {
                    at.entry(f).or_default().insert(e.id());
                }
            }
            let one_side = |a: usize, b: usize| {
                let (a, b) = (self.by.sides.get(a), self.by.sides.get(b));
                a == b && matches!(a, Some(PieceSide::Ahead | PieceSide::Behind))
            };
            let is_kept = |f: &usize| kept.get(*f).copied().unwrap_or(false);
            let lost = at
                .iter()
                .filter(|(f, _)| is_kept(f))
                .any(|(a, mine)| at.iter().filter(|(f, _)| !is_kept(f)).any(|(b, theirs)| one_side(*a, *b) && mine.is_disjoint(theirs)));
            if lost {
                out.extend(v.edges().filter_map(|e| ids.edge_index(e.id())).map(|e| (e, v3(v.point()))));
            }
        }
        Ok(out)
    }

    /// The stretches read but not proved, of the edges `which` picks.
    fn stretches(&self, name: &str, which: impl Fn(EdgeId) -> bool) -> Result<Vec<UnprovedSide>> {
        let split = &self.by.split;
        let brep = split.scx()?;
        let mut out = Vec::new();
        for (id, (k, [lo, hi])) in self.sampled.iter().filter(|(id, _)| which(**id)) {
            let t = 0.5 * (lo + hi);
            let point = match brep.edge(*id).map(scx_brep::Edge::shape) {
                Some(EdgeShape::Curve { curve, .. }) => Some(v3(curve.point(t))),
                _ => None,
            };
            let site = Site { point, edge: Some(*k), parameter: Some(t), body: Some(split.clone()), ..Site::default() };
            out.push(UnprovedSide { of_first: name == "first", over: [*lo, *hi], at: site.into(), neck_lost: None });
        }
        Ok(out)
    }
}

/// A surface split where a tool meets it (one whole surface), or left as it is where the tool runs
/// along its joins: the side of the tool each of its pieces is on, and what parts them. What parts
/// two pieces is that they are on different sides, and nothing about the edge between them: an
/// edge the split made along a tangent contact, or a join of the surface that lies on the tool,
/// joins its pieces where they are on one side, wherever else the tool crosses.
struct Parted {
    split: Body,
    sides: Vec<PieceSide>,
    /// By each edge two pieces share, and the two (every pair, where more than two do).
    joins: BTreeMap<(EdgeId, [usize; 2]), Join>,
    /// Why a side of it can't be told, where one can't.
    why: &'static str,
}

/// The side of the tool a piece is on ([`Reading::of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PieceSide {
    Ahead,
    Behind,
    /// On the tool, between pieces on both sides of it (or, for a tool without end, no piece on
    /// either).
    On,
    /// It can't be told, and it changes what parts.
    Unsure,
    /// It hangs together with pieces on both sides, round an end of the tool.
    Both,
    /// The tool ends somewhere, and comes to nothing this piece hangs together with.
    Apart,
}

/// What an edge does to two pieces that share it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Join {
    Joins,
    Parts,
    Unsure,
}

impl Join {
    /// Between pieces on these sides.
    fn of(a: Option<&PieceSide>, b: Option<&PieceSide>) -> Join {
        match (a, b) {
            (Some(PieceSide::Unsure) | None, _) | (_, Some(PieceSide::Unsure) | None) => Join::Unsure,
            (a, b) if a == b => Join::Joins,
            _ => Join::Parts,
        }
    }
}

impl Parted {
    /// [`Reading::of`] for a tool that runs on without end. A piece is on the side it goes past the
    /// zone on ([`ToolSide::beyond`]). Pieces that lie within the zone all over, together with
    /// those of them they share an edge with, go with the side of the pieces beside them where
    /// that is one side: the tool only touches the surface there. Where it is both, the tool
    /// crosses the surface along them, and they are on neither.
    ///
    /// The zone is 1e-5 mm ([`ZONE`]), or the recorded accuracy of a coarser join of the piece that
    /// lies on the tool within it: how far the piece goes from there is known no better. Where it
    /// can't be proved whether such a join does, the piece is measured against both zones, and its
    /// side is told only where they agree.
    fn by_pieces(split: Body, side: &ToolSide) -> Result<Parted> {
        let ids = ids_of(&split)?;
        let history = split.history();
        // By face: its zone, and what it would be with every join that may lie on the tool.
        let mut zones = vec![[ZONE; 2]; split.face_count()];
        let mut meets: Vec<(EdgeId, usize, [usize; 2])> = Vec::new();
        let mut known: BTreeMap<EdgeId, Held> = BTreeMap::new();
        for (k, e) in edges_in_order(&split)? {
            let pairs = crate::splitface::face_pairs(ids, e);
            let own = zone_of(e);
            // An edge the cut made is as near the tool as the cut is: it says nothing of its faces.
            if own > ZONE && !pairs.is_empty() && !made_by_the_cut(history, k) {
                let held = side.holds_edge(e)?;
                known.insert(e.id(), held);
                for f in pairs.iter().flatten() {
                    if let Some([sure, may]) = zones.get_mut(*f) {
                        if held == Held::On {
                            *sure = sure.max(own);
                        }
                        if held != Held::Off {
                            *may = may.max(own);
                        }
                    }
                }
            }
            meets.extend(pairs.into_iter().map(|p| (e.id(), k, p)));
        }
        let inner = crate::splitface::inner_points(&split)?;
        let mut reach = Vec::with_capacity(zones.len());
        for (face, [sure, may]) in zones.iter().enumerate() {
            let at = inner.get(face).copied().flatten();
            let near = side.beyond(&split, face, at, *sure)?;
            let far = if may > sure { side.beyond(&split, face, at, *may)? } else { near };
            reach.push(either_zone(near, far));
        }
        let sides = sides_of(&reach, &meets.iter().map(|(_, _, p)| *p).collect::<Vec<_>>());
        let brep = split.scx()?;
        for (id, k, [a, b]) in &meets {
            let opposite = matches!(
                (reach.get(*a), reach.get(*b)),
                (Some(SideReach::Ahead), Some(SideReach::Behind)) | (Some(SideReach::Behind), Some(SideReach::Ahead))
            );
            // Proved on different sides, the two part here whether or not the edge between them can
            // be proved within its zone ([`Held::Unsure`]).
            if opposite
                && !made_by_the_cut(history, *k)
                && let Some(e) = brep.edge(*id)
                && known.get(id).map_or_else(|| side.holds_edge(e), |h| Ok(*h))? == Held::Off
            {
                let (at, site) = edge_middle(e).map_or_else(Default::default, |p| place(format!(" at {}", point_text(p)), Site::point(p)));
                return Err(KernelError::Failed(format!(
                    "trim: the faces that meet{at} lie on both sides of the other surface, but it does not cut them"
                ))
                .at(site));
            }
        }
        let joins = meets.iter().map(|(id, _, p)| ((*id, *p), Join::of(sides.get(p[0]), sides.get(p[1])))).collect();
        Ok(Parted { split, sides, joins, why: "it goes just as far as the tolerance" })
    }

    /// [`Reading::of`] for a tool that ends somewhere (a spline's face). Past its end the offset
    /// from its nearest point has a sign, but no side: a piece no cut meets can have both. So
    /// pieces that share a join off the tool hang together, whatever those signs, and a side is told
    /// only at an edge the cut made, or a join on the tool: the one each piece leaves it on
    /// ([`ToolSide::leaves`]), against that edge's own zone. All that hangs together with the piece
    /// has that side, unless it comes to another cut from the other side: then it has both. Pieces
    /// within the zone all over go with those beside them, as in [`Parted::by_pieces`]. What no cut
    /// comes to has no side, also where it lies within the zone.
    ///
    /// A side that is not proved all along its edge is taken as read, and comes with the parts, where
    /// `read`; else it is not told.
    ///
    /// A join that can't be proved on the tool or off it tells no side. It joins its pieces where
    /// they leave it on one side; else that is not told, and where what hangs together depends on
    /// it, nor are the sides.
    fn by_cuts(split: Body, side: &ToolSide, read: bool) -> Result<(Parted, Sampled)> {
        let ids = ids_of(&split)?;
        let history = split.history();
        // The edges a side is told at, and those that may be such or not.
        let (mut cuts, mut open) = (BTreeSet::new(), BTreeSet::new());
        // By face: 1e-5 mm, or the accuracy of a coarser join of it that lies on the tool; and
        // whether it has a join that may.
        let mut zones = vec![(ZONE, false); split.face_count()];
        for (k, e) in edges_in_order(&split)? {
            let pairs = crate::splitface::face_pairs(ids, e);
            if pairs.is_empty() {
                continue;
            }
            if made_by_the_cut(history, k) {
                cuts.insert(e.id());
                continue;
            }
            let held = side.holds_edge(e)?;
            match held {
                Held::On => cuts.insert(e.id()),
                Held::Unsure => open.insert(e.id()),
                Held::Off => continue,
            };
            for f in pairs.iter().flatten() {
                if let Some((zone, may)) = zones.get_mut(*f) {
                    if held == Held::On {
                        *zone = zone.max(zone_of(e));
                    } else {
                        *may = true;
                    }
                }
            }
        }
        // What hangs together by joins off the tool, and by those that may be on it too.
        let (part, count) = crate::splitface::regions_where(&split, |e, _| Ok(cuts.contains(&e.id()) || open.contains(&e.id())))?;
        let (whole, _) = crate::splitface::regions_where(&split, |e, _| Ok(cuts.contains(&e.id())))?;
        let part_of = |f: usize| part.get(f).copied().unwrap_or(usize::MAX);
        let inner = crate::splitface::inner_points(&split)?;
        // Whether each part is proved within the zone all over, asked where no side is told at a cut.
        let mut asked: BTreeMap<usize, bool> = BTreeMap::new();
        let mut within = |p: usize| -> Result<bool> {
            if let Some(known) = asked.get(&p) {
                return Ok(*known);
            }
            let mut all = true;
            for f in part.iter().enumerate().filter_map(|(f, q)| (*q == p).then_some(f)) {
                let (zone, may) = zones.get(f).copied().unwrap_or((ZONE, true));
                if may || side.beyond(&split, f, inner.get(f).copied().flatten(), zone)? != SideReach::Within {
                    all = false;
                    break;
                }
            }
            asked.insert(p, all);
            Ok(all)
        };
        let mut sampled = Sampled::new();
        let mut doubted = false;
        let mut leaves = |k: usize, e: scx_brep::Edge<'_>, f: usize| -> Result<Option<bool>> {
            let Some(told) = side.leaves(&split, e, f)? else { return Ok(None) };
            if let Some([lo, hi]) = told.unproved {
                if !read {
                    doubted = true;
                    return Ok(None);
                }
                let (_, over) = sampled.entry(e.id()).or_insert((k, [lo, hi]));
                *over = [over[0].min(lo), over[1].max(hi)];
            }
            Ok(Some(told.ahead))
        };
        let mut joins: BTreeMap<(EdgeId, [usize; 2]), Join> = BTreeMap::new();
        // A node for each side a part leaves a cut on.
        let mut nodes: Vec<(usize, SideReach)> = Vec::new();
        let mut meets: Vec<[usize; 2]> = Vec::new();
        let mut at_cut: Vec<(EdgeId, [usize; 2])> = Vec::new();
        for (k, e) in edges_in_order(&split)? {
            if open.contains(&e.id()) {
                for pair in crate::splitface::face_pairs(ids, e) {
                    let join = open_join(leaves(k, e, pair[0])?, leaves(k, e, pair[1])?);
                    joins.insert((e.id(), pair), join);
                }
            }
            if !cuts.contains(&e.id()) {
                continue;
            }
            for pair in crate::splitface::face_pairs(ids, e) {
                let mut ends = [0; 2];
                for (end, f) in ends.iter_mut().zip(pair) {
                    let reach = match leaves(k, e, f)? {
                        Some(true) => SideReach::Ahead,
                        Some(false) => SideReach::Behind,
                        None if within(part_of(f))? => SideReach::Within,
                        None => SideReach::Unsure { lean: None },
                    };
                    let node = (part_of(f), reach);
                    *end = nodes.iter().position(|n| *n == node).unwrap_or(nodes.len());
                    if *end == nodes.len() {
                        nodes.push(node);
                    }
                }
                meets.push(ends);
                at_cut.push((e.id(), pair));
            }
        }
        let told = sides_of(&nodes.iter().map(|(_, r)| *r).collect::<Vec<_>>(), &meets);
        for ((e, pair), [a, b]) in at_cut.into_iter().zip(&meets) {
            joins.insert((e, pair), Join::of(told.get(*a), told.get(*b)));
        }
        let mut of_part = Vec::with_capacity(count);
        for p in 0..count {
            let found: Vec<PieceSide> = nodes.iter().zip(&told).filter(|((q, _), _)| *q == p).map(|(_, s)| *s).collect();
            of_part.push(match found.as_slice() {
                [] => PieceSide::Apart,
                found => one_side(found),
            });
        }
        let sides = part.iter().map(|p| of_part.get(*p).copied().unwrap_or(PieceSide::Unsure)).collect::<Vec<_>>();
        let sides = agreed(&sides, &whole);
        let why = if doubted {
            "at a cut it was read at a few places, and could not be proved between them"
        } else {
            "the other surface ends beside it, or runs too near it"
        };
        Ok((Parted { split, sides, joins, why }, sampled))
    }

    /// Whether the tool crosses the surface: it parts what hangs together.
    ///
    /// # Errors
    /// A failure with the place where that hangs on a side that can't be told, or where the tool
    /// only slits the surface: it crosses it, and the two sides hang together round the tool's end.
    fn parts(&self) -> Result<bool> {
        // One region for each piece of the surface that hangs together, where nothing parts.
        let (_, whole) = crate::splitface::regions_where(&self.split, |_, _| Ok(false))?;
        if self.regions(false)?.1 > whole {
            return Ok(true);
        }
        let found = |j: Join| -> Result<Option<(String, Placed)>> {
            let Some(((id, _), _)) = self.joins.iter().find(|(_, k)| **k == j) else { return Ok(None) };
            let at = self.split.scx()?.edge(*id).and_then(edge_middle);
            Ok(Some(at.map_or_else(|| ("an edge of it".into(), Placed::default()), |p| place(point_text(p), Site::point(p)))))
        };
        if self.regions(true)?.1 > whole
            && let Some((at, site)) = found(Join::Unsure)?
        {
            return Err(KernelError::Failed(format!("trim: whether the other surface crosses this one at {at} can't be told: {}", self.why)).at(site));
        }
        if let Some((at, site)) = found(Join::Parts)? {
            return Err(KernelError::Invalid(format!(
                "the other surface cuts this one at {at} but does not part it: the two sides hang together round the other one's end"
            ))
            .at(site));
        }
        Ok(false)
    }

    /// The regions the cut parts the surface into: for each piece the region it lies in, and how
    /// many there are; where it can't be told whether an edge parts its pieces, `most` says it does.
    fn regions(&self, most: bool) -> Result<(Vec<usize>, usize)> {
        crate::splitface::regions_where(&self.split, |e, pair| {
            Ok(match self.joins.get(&(e.id(), pair)) {
                Some(Join::Parts) => true,
                Some(Join::Unsure) => most,
                Some(Join::Joins) | None => false,
            })
        })
    }

    /// Every piece.
    fn all(&self) -> Vec<usize> {
        (0..self.split.face_count()).collect()
    }

    /// Only piece `face`, for [`Parted::untold`].
    fn only(&self, face: usize) -> Vec<bool> {
        (0..self.split.face_count()).map(|f| f == face).collect()
    }

    /// The failure where what is kept hangs on the side of the pieces `which` marks. It names one
    /// place, whatever order the faces are in: the first of theirs by its coordinates.
    fn untold(&self, which: &[bool]) -> Result<KernelError> {
        let inner = crate::splitface::inner_points(&self.split)?;
        let at = |f: usize| inner.get(f).copied().flatten().map_or([f64::INFINITY; 3], |p| [p.x, p.y, p.z]);
        let order = |a: &usize, b: &usize| at(*a).iter().zip(at(*b)).map(|(a, b)| a.total_cmp(&b)).find(|o| o.is_ne()).unwrap_or(a.cmp(b));
        let face = which.iter().enumerate().filter_map(|(f, w)| w.then_some(f)).min_by(order).unwrap_or(0);
        let (piece, site) = piece_at(&inner, face);
        let why = match self.sides.get(face) {
            Some(PieceSide::Both) => "it passes round the other one's end",
            Some(PieceSide::Apart) => "the other surface ends, and does not cut that part of this one",
            _ => self.why,
        };
        Ok(KernelError::Failed(format!("trim: which side of the other surface {piece} is on can't be told: {why}")).at(site))
    }
}

/// What a join does that can't be proved on the tool nor off it, by the sides its two pieces leave
/// it on: off the tool it joins them, and on it too where they leave it on one side.
fn open_join(a: Option<bool>, b: Option<bool>) -> Join {
    if a.is_some() && a == b { Join::Joins } else { Join::Unsure }
}

/// The side of what leaves cuts on the sides `found` (one at least).
fn one_side(found: &[PieceSide]) -> PieceSide {
    match found {
        [one, rest @ ..] if rest.iter().all(|s| s == one) => *one,
        found if found.contains(&PieceSide::Unsure) => PieceSide::Unsure,
        _ => PieceSide::Both,
    }
}

/// `sides`, not told where pieces that may hang together (`whole`, the part of each with every
/// join that may be off the tool joining) are given different ones.
fn agreed(sides: &[PieceSide], whole: &[usize]) -> Vec<PieceSide> {
    let of = |w: &usize| sides.iter().zip(whole).filter(|(_, v)| *v == w).map(|(s, _)| *s).collect::<Vec<_>>();
    sides.iter().zip(whole).map(|(s, w)| if of(w).iter().all(|t| t == s) { *s } else { PieceSide::Unsure }).collect()
}

/// The ids of a split surface.
fn ids_of(x: &Body) -> Result<&crate::scx::Ids> {
    x.ids().ok_or_else(|| KernelError::Failed("trim: the body has no scx ids".into()))
}

/// How far a piece goes where which of two zones it has can't be told, from how far it goes against
/// each (`near` the smaller): what both say, else past the smaller one only, on that side.
fn either_zone(near: SideReach, far: SideReach) -> SideReach {
    match (near, far) {
        (a, b) if a == b => a,
        (SideReach::Ahead, _) => SideReach::Unsure { lean: Some(true) },
        (SideReach::Behind, _) => SideReach::Unsure { lean: Some(false) },
        (a, _) => a,
    }
}

/// The side each piece is on for [`Reading::of`], from how far each goes (`reach`) and the pairs that
/// share an edge (`meets`); [`PieceSide::Unsure`] where one can't be told and it changes what parts.
fn sides_of(reach: &[SideReach], meets: &[[usize; 2]]) -> Vec<PieceSide> {
    let loose = |f: usize| matches!(reach.get(f), Some(SideReach::Within | SideReach::Unsure { .. }));
    let own = |f: usize| match reach.get(f) {
        Some(SideReach::Ahead) => (true, false),
        Some(SideReach::Behind) => (false, true),
        Some(SideReach::Unsure { lean }) => (*lean != Some(false), *lean != Some(true)),
        Some(SideReach::Within) | None => (false, false),
    };
    let mut sides = vec![PieceSide::On; reach.len()];
    let mut seen = vec![false; reach.len()];
    for first in 0..reach.len() {
        if seen.get(first).copied().unwrap_or(true) {
            continue;
        }
        // `first`, and where it is within its zone the pieces that are too and hang together with it.
        let (mut group, mut open) = (Vec::new(), vec![first]);
        let (mut ahead, mut behind) = (false, false);
        while let Some(f) = open.pop() {
            match seen.get_mut(f) {
                Some(s) if !*s => *s = true,
                _ => continue,
            }
            group.push(f);
            let (a, b) = own(f);
            (ahead, behind) = (ahead || a, behind || b);
            if !loose(f) {
                continue;
            }
            for g in meets.iter().filter_map(|[a, b]| if *a == f { Some(*b) } else { (*b == f).then_some(*a) }) {
                if loose(g) {
                    open.push(g);
                } else {
                    let (a, b) = own(g);
                    (ahead, behind) = (ahead || a, behind || b);
                }
            }
        }
        let unsure = group.iter().any(|f| matches!(reach.get(*f), Some(SideReach::Unsure { .. })));
        let side = match (ahead, behind) {
            (true, true) if unsure => PieceSide::Unsure,
            (true, false) => PieceSide::Ahead,
            (false, true) => PieceSide::Behind,
            _ => PieceSide::On,
        };
        for f in group {
            if let Some(s) = sides.get_mut(f) {
                *s = side;
            }
        }
    }
    sides
}

/// Whether the cut made edge `k` of a split surface (`history`, over the surface): no edge of the
/// surface was it before.
fn made_by_the_cut(history: Option<&crate::history::History>, k: usize) -> bool {
    history.and_then(|h| h.edges.get(k)).is_some_and(|p| !p.origins.iter().any(|o| matches!(o, crate::history::EdgeOrigin::Edge { .. })))
}

/// Piece `face` in a failure's words, and its place.
fn piece_at(inner: &[Option<Vec3>], face: usize) -> (String, Placed) {
    match inner.get(face).copied().flatten() {
        Some(p) => place(format!("the piece at {}", point_text(p)), Site::point(p)),
        None => ("a piece of the surface".into(), Placed::default()),
    }
}

/// For each point, the face of `body` nearest it, by each face's exact closest point. A point as
/// near (within [`touch_of`]) a face of another region (`region`, each face's) as its nearest is
/// on the cut between them and refused, as the whole-sheet trim refuses it; equals in one region
/// (a point on a join the cut does not run along) pick the first.
fn closest_faces(body: &Body, at: &[Vec3], region: &[usize]) -> Result<Vec<usize>> {
    let tol = touch_of(body);
    at.iter()
        .map(|p| {
            let mut gaps = Vec::with_capacity(body.face_count());
            for face in 0..body.face_count() {
                let d = crate::distance::point_closest(*p, body, crate::distance::Members::Faces(&[face]))?.ok_or_else(unmeasured)?.distance;
                if !d.is_finite() {
                    return Err(unmeasured());
                }
                gaps.push((d, face));
            }
            let mut best: Option<(f64, usize)> = None;
            for (d, face) in &gaps {
                if best.is_none_or(|(b, _)| *d < b) {
                    best = Some((*d, *face));
                }
            }
            let (d, face) = best.ok_or_else(unmeasured)?;
            if gaps.iter().any(|(e, f)| region.get(*f) != region.get(face) && *e - d <= tol) {
                return Err(pick_on_the_cut());
            }
            Ok(face)
        })
        .collect()
}

/// A point to keep as near one region as another.
fn pick_on_the_cut() -> KernelError {
    KernelError::Invalid("a point to keep lies on a cut: pick inside the part to keep".into())
}

/// Two surface bodies trimmed by each other, `a` keeping what `keep_a` says and `b` what `keep_b`
/// says. Each is cut where the other meets it, on every face it crosses: by the other's surface
/// (extended) when the other is one face, or several faces all on one surface (coplanar stitched
/// patches); else, when the other's faces lie on several surfaces (an extrude of several
/// segments, a sheet with a bent extension), by the other's whole sheet as it is, as Trim by a
/// cutting sheet cuts ([`trim_sheet_keep`]). Such a sheet that meets a surface only inside it,
/// without parting it, is refused. A surface that stops short of the other is extended to meet it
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
///
/// For a caller with nowhere to show a warning: where a result hangs on a side that was read and
/// not proved ([`UnprovedSide`]) it is refused, with the place. [`mutual_trim_noted_telling`] gives both.
pub fn mutual_trim(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, extend: bool) -> Result<(Body, Body)> {
    mutual_trim_noted(a, b, keep_a, keep_b, extend, ShortSides::Every).map(|(ta, tb, _)| (ta, tb))
}

/// The refusal of a mutual trim that hangs on a side that was read and not proved, with the place
/// of the first, for a caller with nowhere to show a warning.
fn all_proved(unproved: Vec<UnprovedSide>) -> Result<()> {
    let Some(u) = unproved.into_iter().next() else { return Ok(()) };
    let name = if u.of_first { "first" } else { "second" };
    let near = u.at.at.point.map(|[x, y, z]| point_text(Vec3::new(x, y, z))).unwrap_or_default();
    Err(KernelError::Failed(format!(
        "trim: which side of the other surface the {name} surface leaves the cut near {near} on was read at a few places, not proved"
    ))
    .at(u.at))
}

/// [`mutual_trim_noted_telling`] for a caller with nowhere to show a warning: refused, as
/// [`mutual_trim`] is, where a result hangs on a side that was not proved.
pub fn mutual_trim_noted(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend: bool,
    sides: ShortSides,
) -> Result<(Body, Body, Vec<FurtherSide>)> {
    let (ta, tb, further, unproved) = mutual_trim_noted_telling(a, b, keep_a, keep_b, extend, sides)?;
    all_proved(unproved)?;
    Ok((ta, tb, further))
}

/// [`mutual_trim`] with a surface that stops short extended at `sides`, and what came of its
/// sides besides the one nearest the other ([`every_short_side`], [`every_end`]): a
/// [`FurtherSide`] for those extended there or, where one can't be, left short, which a feature
/// shows as its warning ([`FurtherSide::note`]). With [`ShortSides::Nearest`] none is looked for.
/// Last, the places where a result hangs on a side that was read and not proved: under
/// [`crate::rigor::Rigor::Fast`] only, as a certified trim refuses there. The caller must show
/// them with the result it keeps ([`note_unproved_sides`]).
///
/// A further end of a surface whose faces lie on several surfaces ([`every_end`]) can also be what
/// makes the trim fail: its cut ends inside the other surface, or it already touches the end by
/// which that one has to be extended. Where the trim fails with one extended, it is made with the
/// nearest sides alone, and the further ones are told as left short. The first failure stays where
/// that fails too. (Only a stop is passed on without that second try: the nearest sides alone are
/// what a trim always extended, so what they build stands.)
pub fn mutual_trim_noted_telling(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend: bool,
    sides: ShortSides,
) -> Result<(Body, Body, Vec<FurtherSide>, Vec<UnprovedSide>)> {
    let mut further = Vec::new();
    let refused = match trimmed(a, b, keep_a, keep_b, extend, sides, &mut further) {
        Ok((ta, tb, unproved)) => return Ok((ta, tb, further, unproved)),
        Err(e) => e,
    };
    if work_stopped(&refused) || further.iter().all(|side| side.left_short.is_some()) {
        return Err(refused);
    }
    match trimmed(a, b, keep_a, keep_b, extend, ShortSides::Nearest, &mut Vec::new()) {
        Ok((ta, tb, unproved)) => {
            let why = format!("extended there too, the two can't be trimmed by each other: {}", said(&refused));
            for side in further.iter_mut().filter(|side| side.left_short.is_none()) {
                side.left_short = Some(why.clone());
            }
            Ok((ta, tb, further, unproved))
        }
        Err(e) if work_stopped(&e) => Err(e),
        Err(_) => Err(refused),
    }
}

/// What an earlier cut left of the surface `sheet` (`part`, or `sheet` itself where none has been
/// made), cut by `tool` as [`mutual_trim_noted_telling`] cuts it, keeping what `keep` says: one step
/// of a trim of several surfaces, each cut by every other in turn (main's #41914). `sheet` is asked
/// whether it reaches the tool, not `part`: where it does, a part the tool passes by stays as it is,
/// as the cut runs through what is already gone, less its pieces on the other side of the tool than
/// the one point to keep. Where it does not, `part` and the tool are trimmed as two surfaces are
/// (`keep_tool` is what the tool keeps), and the first `bool` says so: `part` may then be extended
/// past an earlier cut. Then what came of the further sides of `part` (the first) and of `tool`,
/// extended at `sides` there; the places are those where the result hangs on a side that was read and not proved
/// ([`UnprovedSide::of_first`]: `part`). The result's history is over `[part]`.
pub fn mutual_trim_part_telling(
    part: &Body,
    sheet: &Body,
    tool: &Body,
    keep: TrimKeep,
    keep_tool: TrimKeep,
    extend: bool,
    sides: ShortSides,
) -> Result<(Body, bool, Vec<FurtherSide>, Vec<UnprovedSide>)> {
    for x in [part, sheet, tool] {
        x.require_brep("trim")?;
        if !x.is_surface() {
            return Err(KernelError::Invalid("a mutual trim takes surfaces, not solids".into()));
        }
    }
    check_keep(&keep)?;
    let on_tool = SplitTool::Face { body: tool, face: 0 };
    let one = on_one_surface(tool);
    let mut unproved = Vec::new();
    if part.face_count() == 1 && tool.face_count() == 1 {
        match relation(part, &on_tool, "first", &mut unproved)? {
            Relation::Crosses(cut) => {
                let cut = cut.keep(part, &on_tool, keep, "first", &mut unproved)?;
                return Ok((cut, false, Vec::new(), unproved));
            }
            Relation::Ends => return Ok((whole(part), false, Vec::new(), unproved)),
            Relation::Short => {}
        }
    } else {
        match meet(part, tool, one, keep, "first", &mut unproved)? {
            Meet::Cut(cut) => return Ok((*cut, false, Vec::new(), unproved)),
            Meet::Ends => return Ok((whole(part), false, Vec::new(), unproved)),
            Meet::Reaches | Meet::Short => {}
        }
    }
    if !matches!(miss(sheet, tool, one)?, Miss::None) {
        let (cut, _, further, unproved) = mutual_trim_noted_telling(part, tool, keep, keep_tool, extend, sides)?;
        // The tool's own result is not given here, so what only that hangs on is not told.
        return Ok((cut, true, further, unproved.into_iter().filter(|u| u.of_first).collect()));
    }
    let dropped = match (one, keep) {
        (true, TrimKeep::Side(p)) => dropped_of(&side_kept(sheet, part, &on_tool, p)?)?,
        _ => Vec::new(),
    };
    let left = if dropped.is_empty() { whole(part) } else { crate::surfaces::faces_taken_away(part, &dropped)? };
    Ok((left, false, Vec::new(), unproved))
}

/// The surfaces `a` and `b`, the one that stops short of the other extended to meet it as
/// [`mutual_trim_noted_telling`] extends it at `sides` (what `keep_a` and `keep_b` keep says only which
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
    // An extended surface is returned as extended, not cut, so no side it hangs on is unproved.
    match mutual_trim_noted_telling(a, b, keep_a, keep_b, true, sides) {
        Ok((ta, tb, further, _)) => Ok(([a_short.then_some(ta), b_short.then_some(tb)], further)),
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
            // extended up to as it is: up to the surface of one of its faces then.
            if !self.one {
                match crate::extend_surface(part, at, &natural(ExtendLimit::UpToBody(sheet))) {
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
    let rim = boundary(sheet)?;
    let extend = |body: &Body, at: &[Vec3]| match to.sheets.first() {
        Some(up_to) if to.one && !landing => {
            let tool = SplitTool::Face { body: up_to, face: 0 };
            crate::extend_surface(body, at, &natural(ExtendLimit::UpTo(&tool))).map(Some)
        }
        _ => to.meet(body, at),
    };
    let mut extended = Vec::new();
    for side in other_sides(&rim, &[], &gap)? {
        let Some(at) = heading_side(sheet, &rim, &side, &gap)? else { continue };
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
fn heading_side(x: &Body, rim: &Boundary, side: &[usize], gap: &Gap) -> Result<Option<Vec<Vec3>>> {
    let edges = || side.iter().filter_map(|k| Some((rim.edges.get(*k)?.0, *rim.edge_ids.get(*k)?)));
    for (mid, edge) in edges() {
        if heads_toward(x, edge, mid, gap)? {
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
    let rim = boundary(part)?;
    let mut own = Vec::with_capacity(rim.edges.len());
    for (mid, _) in &rim.edges {
        own.push(own_edges(sheet, std::slice::from_ref(mid))?);
    }
    let cut_corners: Vec<VertexId> = rim.edges.iter().zip(&own).filter(|(_, own)| !**own).flat_map(|((_, ends), _)| *ends).collect();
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
        let Some(middles) = heading_side(part, &rim, &side, &gap)? else { continue };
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
    // Only whether they meet is asked, so what a cut would leave unproved is not told.
    let asked = &mut Vec::new();
    if one {
        return Ok(match face_meet(x, &SplitTool::Face { body: other, face: 0 }, false, "first", asked)? {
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
    Ok(match face_meet(x, &SplitTool::Face { body: other, face }, true, "first", asked)? {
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

/// [`mutual_trim_noted_telling`] at `sides`, once; `told` is given what came of the further sides, also of
/// those extended before a failure.
fn trimmed(
    a: &Body,
    b: &Body,
    keep_a: TrimKeep,
    keep_b: TrimKeep,
    extend: bool,
    sides: ShortSides,
    told: &mut Vec<FurtherSide>,
) -> Result<(Body, Body, Vec<UnprovedSide>)> {
    let mut unproved = Vec::new();
    let read = &mut unproved;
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
        let (ta, tb, further) = mutual_trim_faces(a, b, keep_a, keep_b, extend, sides, read)?;
        told.extend(further);
        return Ok((ta, tb, unproved));
    }
    let (one_a, one_b) = (on_one_surface(a), on_one_surface(b));
    let (ma, mb) = (meet(a, b, one_b, keep_a, "first", read)?, meet(b, a, one_a, keep_b, "second", read)?);
    // A surface that reaches the surface of the sheet's face nearest it, while the sheet is cut
    // or ended on by the surface (extended) of the first, is the one that stops short: the sheet
    // only needs the first's surface, which it meets.
    let short = |m: &Meet, of_other: &Meet| matches!(m, Meet::Reaches) && matches!(of_other, Meet::Cut(_) | Meet::Ends);
    let (a_short, b_short) = (short(&ma, &mb), short(&mb, &ma));
    let ma = if a_short { Meet::Short } else { ma };
    let mb = if b_short { Meet::Short } else { mb };
    for (m, name) in [(&ma, "first"), (&mb, "second")] {
        if matches!(m, Meet::Short) && !extend {
            return Err(short_of(name));
        }
    }
    // A surface short of one surface is extended up to that surface, which nothing here changes;
    // one short of a sheet, up to that sheet as it is once extended itself. So the surface whose
    // tool is one surface goes first (`a` when both are sheets).
    let a_first = one_b || !one_a;
    let (ea, eb) = if a_first {
        let ea = reach(a, &ma, b, one_b, b, sides, "first", told)?;
        let eb = reach(b, &mb, a, one_a, ea.as_ref().map_or(a, |g| &g.body), sides, "second", told)?;
        (ea, eb)
    } else {
        let eb = reach(b, &mb, a, one_a, a, sides, "second", told)?;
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
    let (to_b, to_a) = (SplitTool::Face { body: b, face: 0 }, SplitTool::Face { body: a, face: 0 });
    let (ta, tb, further_a) = match &ea {
        Some(g) if one_a => every_short_side(a, g, &Target { one: one_b, tool: &to_b, sheet: sheet_a }, b, tb, None, sides, "first", read)?,
        _ => (ta, tb, None),
    };
    let (tb, ta, further_b) = match &eb {
        Some(g) if one_b => every_short_side(b, g, &Target { one: one_a, tool: &to_a, sheet: sheet_b }, a, ta, None, sides, "second", read)?,
        _ => (tb, ta, None),
    };
    told.extend(further_a.into_iter().chain(further_b));
    Ok((ta, tb, unproved))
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
    sides: ShortSides,
    unproved: &mut Vec<UnprovedSide>,
) -> Result<(Body, Body, Vec<FurtherSide>)> {
    let on_a = SplitTool::Face { body: b, face: 0 };
    let on_b = SplitTool::Face { body: a, face: 0 };
    let ra = relation(a, &on_a, "first", unproved)?;
    if matches!(ra, Relation::Short) {
        let ga = grown(a, &on_a, extend, "first")?;
        let recut = |g: &Body, unproved: &mut Vec<UnprovedSide>| cut_by(b, &SplitTool::Face { body: g, face: 0 }, keep_b, extend, "second", unproved);
        let tb = recut(&ga.body, unproved)?;
        let target = Target { one: true, tool: &on_a, sheet: b };
        let (ga, tb, further) = every_short_side(a, &ga, &target, b, tb, Some(&recut), sides, "first", unproved)?;
        return Ok((ga, tb, further.into_iter().collect()));
    }
    let rb = relation(b, &on_b, "second", unproved)?;
    if matches!(rb, Relation::Short) {
        let gb = grown(b, &on_b, extend, "second")?;
        let recut = |g: &Body, unproved: &mut Vec<UnprovedSide>| cut_by(a, &SplitTool::Face { body: g, face: 0 }, keep_a, extend, "first", unproved);
        let ta = recut(&gb.body, unproved)?;
        let target = Target { one: true, tool: &on_b, sheet: a };
        let (gb, ta, further) = every_short_side(b, &gb, &target, a, ta, Some(&recut), sides, "second", unproved)?;
        return Ok((ta, gb, further.into_iter().collect()));
    }
    let ta = acted(a, &on_a, ra, keep_a, extend, "first", unproved)?;
    let tb = acted(b, &on_b, rb, keep_b, extend, "second", unproved)?;
    Ok((ta, tb, Vec::new()))
}

/// Tells the feature running on this thread that what was kept of `body` hangs on `sides`, each
/// with its place (decision 110). The places are in the frame of the body `shown_on`, whose edges
/// they are not: the cut's own lines show them. For once the operation's result is made.
pub fn note_unproved_sides(body: &str, shown_on: &str, sides: &[UnprovedSide]) {
    if sides.is_empty() {
        return;
    }
    for u in sides {
        let mut at = u.at.located();
        if let Some(edge) = at.edge.as_mut() {
            (edge.body, edge.index, edge.solid) = (Some(shown_on.to_owned()), None, None);
        }
        crate::warning_at(at);
    }
    let near = sides.iter().filter_map(|u| u.at.at.point).map(|[x, y, z]| Vec3::new(x, y, z)).collect();
    let mut necks: Vec<Vec3> = Vec::new();
    for p in sides.iter().filter_map(|u| u.neck_lost) {
        if !necks.contains(&p) {
            necks.push(p);
        }
    }
    crate::validation::feature_note(crate::FeatureNote::TrimSideUnproved { body: body.to_owned(), near, necks });
}

/// Whether every face of surface `x` lies on the surface of its first face (one face, or
/// coplanar stitched patches), by the exact surfaces: the same analytic surface within a
/// millionth of its size inside its box, or the same exact surface definition.
fn on_one_surface(x: &Body) -> bool {
    let tol = touch_of(x);
    let region = x.outline_bounds();
    let first = (crate::face_surface_kind(x, 0), x.face_exact(0));
    (1..x.face_count()).all(|k| match (&first, crate::face_surface_kind(x, k)) {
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
/// it, keeping what `keep` says; ending on it, or only touching it along a line; or short of it
/// ([`relation`]). Else as [`sheet_meet`] says.
fn meet(x: &Body, other: &Body, one: bool, keep: TrimKeep, name: &str, unproved: &mut Vec<UnprovedSide>) -> Result<Meet> {
    if one {
        let tool = SplitTool::Face { body: other, face: 0 };
        return Ok(match relation(x, &tool, name, unproved)? {
            Relation::Crosses(cut) => Meet::Cut(Box::new(cut.keep(x, &tool, keep, name, unproved)?)),
            Relation::Ends => Meet::Ends,
            Relation::Short => Meet::Short,
        });
    }
    sheet_meet(x, other, keep, name)
}

/// How `x` (the `name` surface) meets `sheet`, a surface whose faces lie on several surfaces: cut
/// where the whole sheet parts it, keeping what `keep` says. Where it parts nothing, their
/// faces' exact closest points say whether they touch. Touching, the sheet either meets `x` only
/// inside it (a face of the sheet touches `x` off its boundary edges, [`touches_inside`]), which
/// is refused, or `x` ends on it (every face of the sheet touches `x` only on its boundary, at a
/// corner or along an edge). Apart, `x` stops short, unless it reaches the surface (extended) of
/// the sheet's face nearest it, where the sheet is the one short of `x`.
fn sheet_meet(x: &Body, sheet: &Body, keep: TrimKeep, name: &str) -> Result<Meet> {
    if let Ok(cut) = sheet_trim(x, sheet, keep)? {
        return Ok(Meet::Cut(Box::new(cut)));
    }
    let gaps = gaps(x, sheet)?;
    let touch = touch_of(x);
    let rim = boundary(x)?;
    let mut nearest: Option<(f64, usize)> = None;
    for (face, (gap, on_x)) in gaps.iter().enumerate() {
        if *gap <= touch && touches_inside(x, &rim, sheet, face, *on_x)? {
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
    Ok(match face_meet(x, &SplitTool::Face { body: sheet, face }, true, name, &mut Vec::new())? {
        FaceMeet::Short => Meet::Short,
        FaceMeet::Split(_) | FaceMeet::Ends => Meet::Reaches,
    })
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
    let fid = sheet.face_id(face)?;
    let sides: Vec<usize> = edges_in_order(sheet)?.into_iter().filter(|(_, e)| e.uses().any(|u| u.face().id() == fid)).map(|(k, _)| k).collect();
    for edge in sides {
        let c = crate::distance::edges_closest(sheet, &[edge], x, crate::distance::Members::Faces(&own))?.ok_or_else(unmeasured)?;
        if c.distance <= touch && off_rim(c.to)? {
            return Ok(true);
        }
    }
    let split = match crate::splitface::split_if_crossed(x, &own, &SplitTool::Face { body: sheet, face }).map_err(KernelError::from) {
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
/// face of `x` cuts one, or where the faces that share a join of `x` lie on both sides of the tool
/// ([`Parted::parts`]: it runs along that join: `x` as it is, each face its own; a fold whose faces
/// stay on one side parts nothing, whatever other faces lie beyond); ending on it where the middle or an end (a corner) of a
/// boundary edge of `x` lies on it; else short of it. A tool that stops inside `x` is refused
/// ([`crate::splitface::split_if_crossed`]); where only how they meet is asked (`probe`), it
/// parts nothing.
fn face_meet(x: &Body, tool: &SplitTool, probe: bool, name: &str, unproved: &mut Vec<UnprovedSide>) -> Result<FaceMeet> {
    let all: Vec<usize> = (0..x.face_count()).collect();
    let split = match crate::splitface::split_if_crossed(x, &all, tool).map_err(KernelError::from) {
        // A tool that stops inside `x` parts nothing, so its faces' sides are not asked.
        Err(KernelError::Invalid(_)) if probe => {
            return ends_or_short(x, &ToolSide::of(tool, x)?);
        }
        split => split?,
    };
    if let Some((split, _)) = split
        && split.face_count() > x.face_count()
    {
        return Ok(FaceMeet::Split(Box::new(split)));
    }
    let side = ToolSide::of(tool, x)?;
    if x.face_count() > 1 && Reading::of(whole(x), &side)?.parts(name, unproved)? {
        return Ok(FaceMeet::Split(Box::new(whole(x))));
    }
    ends_or_short(x, &side)
}

/// Whether `x`, which the tool `side` measures does not part, ends on it or stops short of it
/// ([`face_meet`]).
fn ends_or_short(x: &Body, side: &ToolSide) -> Result<FaceMeet> {
    let touch = touch_of(x);
    let rim = boundary(x)?;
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
/// once the other is cut ([`every_short_side`]). A refused extension says which surface it was.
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
    let nearest = crate::extend_surface(x, &at, &natural(target.limit()));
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
    let rim = boundary(x)?;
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
        match end_grown(x, &rim, &side, grown.as_ref(), target, gap) {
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
fn end_grown(x: &Body, rim: &Boundary, side: &[usize], grown: Option<&Grown>, target: &Target, gap: &Gap) -> Result<Option<Grown>> {
    let edges = || side.iter().filter_map(move |k| Some((rim.edges.get(*k)?, *rim.edge_ids.get(*k)?)));
    let mut at = grown.map(|g| g.at.clone()).unwrap_or_default();
    let taken =
        rim.edges.iter().filter(|(mid, _)| at.contains(mid)).any(|(_, ends)| edges().any(|((_, own), _)| own.iter().any(|v| ends.contains(v))));
    if taken {
        return Ok(None);
    }
    let mut heads = false;
    for ((mid, _), edge) in edges() {
        heads = heads || heads_toward(x, edge, *mid, gap)?;
    }
    if !heads {
        return Ok(None);
    }
    at.extend(edges().map(|((mid, _), _)| *mid));
    let body = crate::extend_surface(x, &at, &natural(target.limit())).map_err(|e| match e {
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
    // Only whether it stops short is asked: a trim by what it reaches tells its own sides.
    let m = match face_meet(x, &SplitTool::Face { body: face, face: 0 }, false, "first", &mut Vec::new())? {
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
        let Meet::Cut(cut) = meet(other, &grown.body, on_one_surface(&grown.body), TrimKeep::Side(keep), "second", &mut Vec::new())? else {
            return Ok(None);
        };
        let tool = SplitTool::Face { body: face, face: 0 };
        let target = Target { one: true, tool: &tool, sheet: face };
        let Some(found) = other_short_sides(x, grown, &target, other, &cut)? else { return Ok(None) };
        let first = found.first;
        let at = found.at_with(grown);
        match crate::extend_surface(x, &at, &natural(target.limit())) {
            Ok(body) => Ok(Some((Grown { body, at }, first))),
            Err(e) if halted(&e) || !may_let_go || found.nearest_meets => Err(e),
            Err(_) => {
                let body = crate::extend_surface(x, &found.at, &natural(target.limit()))?;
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
    ExtendOptions { mode: ExtendMode::Natural, limit, neighbours: true, angle: 0.0 }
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
/// narrower than its floor, or a quarter arch whose top end runs level). The first
/// result stands, unchanged, whenever every line is met or no other side is found. Where a side
/// is found but `x` can't be grown there too (the extension refused, or grown it still misses its
/// line, or comes to no line of its own: [`still_short`]), or the lines and sides can't be
/// measured, or the result cut again or checked, the first result stands as well, grown at its one
/// side: a valid sheet, only incomplete, and a design that built with it (a Surface Fillet or
/// Chamfer reaching here too) still builds. That is never silent: the [`FurtherSide`] returned with
/// it names the side not grown, where one was found, and why. With [`ShortSides::Nearest`] no other
/// side is looked for. Only a stop or a kernel failure inside ([`halted`]) is passed on. `unproved`
/// has the sides `cut` hangs on that were not proved, and is given those of the other cut again.
fn every_short_side(
    x: &Body,
    grown: &Grown,
    target: &Target,
    other: &Body,
    cut: Body,
    recut: Option<Recut<'_>>,
    sides: ShortSides,
    name: &'static str,
    unproved: &mut Vec<UnprovedSide>,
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
    let regrown = match crate::extend_surface(x, &at, &natural(target.limit())) {
        Ok(regrown) => regrown,
        Err(e) if halted(&e) => return Err(e),
        Err(e) => return main(cut, Some(first), format!("it can't be continued to the other: {}", said(&e))),
    };
    let mut read = Vec::new();
    let again = match recut {
        None => Ok(cut.clone()),
        Some(recut) => recut(&regrown, &mut read),
    };
    let checked = again.and_then(|again| {
        let missed = still_short(x, &found, grown, &regrown, other, &again)?;
        Ok((missed.map(|(side, why)| (side, why.to_string())), again))
    });
    match checked {
        Ok((None, again)) => {
            if recut.is_some() {
                unproved.retain(|u| u.of_first == (name == "first"));
                unproved.append(&mut read);
            }
            let told = FurtherSide { surface: name, at: Some(first), left_short: None, nearest_let_go: !nearest_meets, there: OtherThere::Cut };
            Ok((regrown, again, Some(told)))
        }
        Ok((Some((side, why)), _)) => main(cut, Some(side), why),
        Err(e) if halted(&e) => Err(e),
        Err(e) => main(cut, Some(first), format!("grown there too, the result can't be cut again or checked: {}", said(&e))),
    }
}

/// The other surface of a mutual trim cut again by the one grown, and the sides that hangs on that were
/// not proved ([`every_short_side`]).
type Recut<'a> = &'a dyn Fn(&Body, &mut Vec<UnprovedSide>) -> Result<Body>;

/// A failure as a note says it: a refusal's reason alone, anything else as the kernel says it.
fn said(e: &KernelError) -> String {
    match e {
        KernelError::Invalid(why) => why.clone(),
        e => e.to_string(),
    }
}

/// The sides of a surface to grow on, besides those it was grown at first ([`other_short_sides`]).
struct OtherSides<'a> {
    /// The surface's boundary, and the gap to the target.
    rim: Boundary,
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
    let gap = target.gap(x)?;
    let nearest_meets = reached > 0 || ends_on(&grown.body, other)?;
    let mut passed = grown.at.clone();
    if !nearest_meets {
        passed.extend(beside_corner(&rim, &gap, &grown.at, touch_of(x))?);
    }
    let mut at = Vec::new();
    let (mut first, mut count) = (None, 0);
    for line in &lines {
        let Some(run) = short_side_facing(x, &rim, &gap, cut, line, &passed)? else { continue };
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
    Ok(first.map(|first| OtherSides { rim, gap, at, first, count, reached, nearest_meets, passed }))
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
    let corners: Vec<VertexId> = rim.edges.iter().filter(|(mid, _)| at.contains(mid)).flat_map(|(_, ends)| *ends).collect();
    let mut farther = Vec::new();
    for side in other_sides(rim, at, gap)? {
        let edges: Vec<&(Vec3, [VertexId; 2])> = side.iter().filter_map(|k| rim.edges.get(*k)).collect();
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
        let run = short_side_facing(x, &found.rim, &found.gap, cut, line, &found.passed)?;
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
/// work was cancelled or its allowance spent ([`work_stopped`]), or the kernel
/// failed inside ([`KernelError::Internal`]: a defect, never a result to fall back from).
pub(crate) fn halted(e: &KernelError) -> bool {
    matches!(e, KernelError::Internal(_)) || work_stopped(e)
}

/// Whether failure `e` is that the work was stopped: cancelled, or its allowance spent.
fn work_stopped(e: &KernelError) -> bool {
    matches!(e, KernelError::Stopped(_)) || crate::stop::current().is_some_and(|s| s.is_stopped()) || crate::watch::stopped()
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
    let mut lines: Vec<(Vec<usize>, Vec<VertexId>)> = Vec::new();
    for (k, e) in edges_in_order(cut)? {
        if e.uses().len() != 1 {
            continue;
        }
        let Some(mid) = edge_middle(e) else { continue };
        if distance_to(mid, other, Members::Faces(&inside))? > touch
            || (!sides.is_empty() && distance_to(mid, other, Members::Edges(&sides))? <= touch)
        {
            continue;
        }
        let (mut edges, mut ends) = (vec![k], vec![e.start().id(), e.end().id()]);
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
fn short_side_facing(x: &Body, rim: &Boundary, gap: &Gap, cut: &Body, line: &[usize], passed: &[Vec3]) -> Result<Option<Vec<Vec3>>> {
    let mut nearest: Option<(f64, usize)> = None;
    for (k, ((mid, _), edge)) in rim.edges.iter().zip(&rim.edge_ids).enumerate() {
        if passed.contains(mid) || !heads_toward(x, *edge, *mid, gap)? {
            continue;
        }
        let d = distance_to(*mid, cut, crate::distance::Members::Edges(line))?;
        if d.is_finite() && nearest.is_none_or(|(n, _)| d < n) {
            nearest = Some((d, k));
        }
    }
    Ok(nearest.map(|(_, k)| run_from(rim, k)))
}

/// Whether `x`, continued across its boundary edge `edge` (its middle `mid`), comes
/// nearer the target `gap` measures: one [`STEP`] out across the edge, square to it within the
/// surface (back along the direction into its face, [`Body::edge_inward`], read from the face's
/// loop), the gap falls by more than [`touch_of`]. The step is at most half the gap at the edge,
/// so the point stepped to never lies past the target, where its gap would grow again: an end a
/// hair above the target still heads toward it. An edge of a hole (not its face's first loop), which Extend refuses, or an edge with no direction into its face there,
/// heads nowhere.
fn heads_toward(x: &Body, edge: usize, mid: Vec3, gap: &Gap) -> Result<bool> {
    let Some(e) = x.scx()?.edge(x.edge_id(edge)?) else { return Ok(false) };
    // A face's first loop is its outer one.
    let Some(face) = e.uses().next().filter(|u| u.lp().index() == 0).map(|u| u.face().id()) else { return Ok(false) };
    let Some(face) = x.ids().and_then(|ids| ids.face_index(face)) else { return Ok(false) };
    let inward = match x.edge_inward(edge, face) {
        Ok(v) => Vec3::from(v),
        Err(e) if halted(&e) => return Err(e),
        Err(_) => return Ok(false),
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
    x.unchanged_step()
}

/// How near a surface ends on the other: a millionth of its size (the pin's mutual-trim reach).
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
enum Relation {
    /// The tool crosses it: `x` split where it does.
    Crosses(Box<Reading>),
    /// It ends on the tool.
    Ends,
    /// It stops short of the tool.
    Short,
}

/// `x` trimmed by `tool` where the tool crosses it; whole where it ends on the tool; extended to
/// the tool first (when `extend`) where it stops short of it.
fn cut_by(x: &Body, tool: &SplitTool, keep: TrimKeep, extend: bool, name: &str, unproved: &mut Vec<UnprovedSide>) -> Result<Body> {
    let met = relation(x, tool, name, unproved)?;
    acted(x, tool, met, keep, extend, name, unproved)
}

/// What [`cut_by`] does once `x` meets `tool` as `r` says ([`relation`]).
fn acted(x: &Body, tool: &SplitTool, r: Relation, keep: TrimKeep, extend: bool, name: &str, unproved: &mut Vec<UnprovedSide>) -> Result<Body> {
    match r {
        Relation::Crosses(cut) => cut.keep(x, tool, keep, name, unproved),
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

/// How `x` meets `tool`, the surface of a face, extended, by the B-rep ([`face_meet`]): crossed
/// where pieces of the split that share an edge lie on different sides of the tool ([`Reading::of`]),
/// however large `x` is and however shallow the crossing; ending on it where the tool splits `x`
/// only along a tangent contact, or where its boundary lies on it; else short of it. A tool that
/// stops inside `x` is refused ([`crate::splitface::split_if_crossed`]), and so is one that cuts
/// `x` through in one place and stops inside it in another.
fn relation(x: &Body, tool: &SplitTool, name: &str, unproved: &mut Vec<UnprovedSide>) -> Result<Relation> {
    Ok(match face_meet(x, tool, false, name, unproved)? {
        FaceMeet::Split(split) => {
            let side = ToolSide::of(tool, x)?;
            if side.may_stop_short()? {
                // The split drops a cut that ends inside a face where another goes through. Asked
                // again of the pieces, that cut is all there is, and is refused.
                crate::splitface::cut_is_whole(&split, tool)?;
            }
            let cut = Reading::of(*split, &side)?;
            if cut.parts(name, unproved)? { Relation::Crosses(Box::new(cut)) } else { Relation::Ends }
        }
        FaceMeet::Ends => Relation::Ends,
        FaceMeet::Short => Relation::Short,
    })
}

/// The edges of `x` in its edge order, with their index there.
fn edges_in_order(x: &Body) -> Result<Vec<(usize, scx_brep::Edge<'_>)>> {
    let b = x.scx()?;
    let ids = x.ids().ok_or_else(|| KernelError::Failed("trim: the body has no scx ids".into()))?;
    Ok(ids.edges.iter().enumerate().filter_map(|(k, id)| b.edge(*id).map(|e| (k, e))).collect())
}

/// The boundary of a surface body: each edge one face uses once, by its middle (half-way along
/// its interval) and its two vertices (its index in `edge_ids`, in the same order), and its index
/// (`ids`, every such edge), and the points its interval ends at
/// (`ends`, the corners); the vertices where an edge two faces share ends (`joins`), and the
/// middle of each such edge (`seams`).
struct Boundary {
    edges: Vec<(Vec3, [VertexId; 2])>,
    edge_ids: Vec<usize>,
    ids: Vec<usize>,
    ends: Vec<Vec3>,
    joins: Vec<VertexId>,
    seams: Vec<Vec3>,
}

fn boundary(x: &Body) -> Result<Boundary> {
    let mut b = Boundary { edges: Vec::new(), edge_ids: Vec::new(), ids: Vec::new(), ends: Vec::new(), joins: Vec::new(), seams: Vec::new() };
    for (k, e) in edges_in_order(x)? {
        let uses = e.uses().len();
        if uses == 0 {
            continue;
        }
        let vertices = [e.start().id(), e.end().id()];
        let mid = edge_middle(e);
        if uses >= 2 {
            b.joins.extend(vertices);
            b.seams.extend(mid);
        } else {
            b.ids.push(k);
            if let Some(m) = mid {
                b.edges.push((m, vertices));
                b.edge_ids.push(k);
            }
            if let EdgeShape::Curve { curve, interval } = e.shape() {
                b.ends.extend([interval.min(), interval.max()].map(|t| v3(curve.point(t))));
            }
        }
    }
    Ok(b)
}

/// Of the boundary edges `edges`, the one whose middle is nearest the other surface by `gap` (a
/// point's distance from it): its gap and its place in `edges`.
fn nearest_of(edges: &[(Vec3, [VertexId; 2])], gap: impl Fn(Vec3) -> Result<f64>) -> Result<(f64, usize)> {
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
    let mut open: Vec<(usize, VertexId)> = b.edges.get(first).map(|(_, [s, e])| vec![(first, *s), (first, *e)]).unwrap_or_default();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PointClass::{OnBoundary, Outside};
    use crate::history::{Change, FaceOrigin};
    use crate::{extrude_sheet, measure, patch_region, stitch};
    use solidcraft_math::det::DetMath;
    use solidcraft_math::plane_geom::WallFace;
    use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::f64::consts::PI;

    /// [`super::meet`], where nothing is left unproved: always so of a certified trim, as here.
    fn meet(x: &Body, other: &Body, one: bool, keep: TrimKeep, name: &str) -> Result<Meet> {
        let mut unproved = Vec::new();
        let met = super::meet(x, other, one, keep, name, &mut unproved)?;
        assert!(unproved.is_empty(), "{unproved:?}");
        Ok(met)
    }

    /// The pieces [`kept_faces`] keeps.
    fn keep_cut(x: &Body, cut: &Parted, tool: &SplitTool, keep: TrimKeep) -> Result<Body> {
        split_less(x, &cut.split, &dropped_of(&kept_faces(x, cut, tool, keep)?)?)
    }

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

    /// A Mutual Trim without Extend, and each side it took that could not be proved.
    fn trim_telling(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep) -> Result<(Body, Body, Vec<UnprovedSide>)> {
        let (a, b, _, unproved) = mutual_trim_noted_telling(a, b, keep_a, keep_b, false, ShortSides::Every)?;
        Ok((a, b, unproved))
    }

    /// A closed can's surface (radius 10, 20 high, 600π in area) trimmed by a solid block over
    /// z = 8 (#34048): 100π + 160π = 260π outside the block and 340π inside it, still a surface. A
    /// point to keep on the block's boundary, a block that holds the whole can and a solid to trim
    /// are refused.
    #[test]
    fn a_solid_trims_a_surface_by_its_side() {
        use std::f64::consts::PI;
        let tank = crate::as_surface(&crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap()).unwrap();
        let block = crate::box_solid(Vec3::new(-15.0, -15.0, 8.0), Vec3::new(15.0, 15.0, 30.0)).unwrap();
        for (keep, want) in [(Vec3::new(0.0, 0.0, 2.0), 260.0 * PI), (Vec3::new(0.0, 0.0, 15.0), 340.0 * PI)] {
            let cut = trim_sheet_keep(&tank, &block, TrimKeep::Side(keep)).unwrap();
            assert!(rel(area(&cut), want) < 1e-9 && cut.face_count() == 2 && cut.is_surface(), "{} vs {want}", area(&cut));
        }
        let low = Vec3::new(0.0, 0.0, 2.0);
        let says = |r: Result<Body>| r.unwrap_err().to_string();
        let on = says(trim_sheet_keep(&tank, &block, TrimKeep::Side(Vec3::new(0.0, 0.0, 8.0))));
        assert!(on.contains("on the solid's boundary"), "{on}");
        let whole = crate::box_solid(Vec3::new(-15.0, -15.0, -5.0), Vec3::new(15.0, 15.0, 30.0)).unwrap();
        let held = says(trim_sheet_keep(&tank, &whole, TrimKeep::Side(low)));
        assert!(held.contains("wholly inside or outside"), "{held}");
        let of_solid = says(trim_sheet_keep(&block, &tank, TrimKeep::Side(low)));
        assert!(of_solid.contains("takes a surface body"), "{of_solid}");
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
        assert_eq!(nearest_faces(&both, &[p]).unwrap(), vec![near]);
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

    /// scx PF6582: a flat sheet at y = 5 rests on a half tube of radius 5 along the ruling at its
    /// top. It parts nothing, so the trim is refused in words that say so and the split makes no
    /// parts; at y = 3 the same sheet cuts it in three, the top one 2 r acos(3/5) over the
    /// height 10.
    #[test]
    fn a_sheet_that_only_touches_does_not_cut() {
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: 0.0, sweep: PI };
        let tube = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 10.0).unwrap();
        let flat = |y: f64| extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(-9.0, y), b: Vec2::new(9.0, y) }]], -5.0, 15.0).unwrap();
        let top = Vec3::new(0.0, 5.0, 5.0);
        let e = trim_sheet_keep(&tube, &flat(5.0), TrimKeep::Side(Vec3::new(5.0, 0.0, 5.0))).unwrap_err();
        assert_eq!(e.to_string(), KernelError::Invalid("the tool only touches the surface and does not cut it".into()).to_string());
        assert!(split_sheet_where_it_cuts(&tube, &flat(5.0)).unwrap().is_none());
        let e = trim_sheet_keep(&tube, &flat(6.0), TrimKeep::Side(top)).unwrap_err();
        assert!(e.to_string().contains("the tool does not cut the surface"), "{e}");
        let kept = trim_sheet_keep(&tube, &flat(3.0), TrimKeep::Side(top)).unwrap();
        let expected = 2.0 * 5.0 * 0.6_f64.det_acos() * 10.0;
        assert!(rel(area(&kept), expected) < 1e-9, "{} vs {expected}", area(&kept));
        assert_eq!(split_sheet_where_it_cuts(&tube, &flat(3.0)).unwrap().map(|parts| parts.len()), Some(3));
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
        let b = top.exact_bounds().unwrap();
        let tolerance = top.tolerance();
        assert!(b.min.z.abs() <= tolerance && (b.max.z - 5.0).abs() <= tolerance, "{b:?}");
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
    /// The areas are the kernel's integrals over the trimmed faces (to a relative 1e-8). The slot's
    /// straight sides drop onto rulings exactly; its round ends lie within the curve tolerance
    /// (a millionth of the body's size, which is under 45) of their true drop and are no longer
    /// than the arcs they come from, 2πa together: the area is within 45e-6 · 2πa < 1e-3 of the
    /// closed form.
    #[test]
    #[ignore = "scx PF5016: trim of a sheet by a circle projected on a cylinder: no closed drop (was: scx gap: ScxRefuses — trim: a circle has no closed drop onto a cylinder)"]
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
        let chain =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(5.0, 0.0) }, Seg2::Line { a: Vec2::new(5.0, 0.0), b: Vec2::new(5.0, 5.0) }];
        let two = extrude_sheet(&Plane::XY, &[chain], 0.0, 5.0).unwrap();
        // An L of two faces (along y = 0, then x = 5 up to y = 5) ends at (5, 5) inside the 10 x 10
        // square, so it does not part it: refused by name, not as unsupported (PF5160).
        let e = mutual_trim(&a, &two, TrimKeep::Side(Vec3::ZERO), TrimKeep::Side(Vec3::ZERO), true).unwrap_err().to_string();
        assert!(e.contains("does not cut it through"), "{e}");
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
    #[ignore = "scx PF11633: a prism cut at the next body with its ends given as faces"]
    fn a_drafted_wall_to_next_ends_at_the_first_body_however_far_it_would_run() {
        let line = [Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0)];
        let wall = solidcraft_math::plane_geom::DirectedWall::new(line, Vec3::new(3.0, 4.0, 0.0), false).unwrap();
        let (neutral, pull) = wall.draft_section().draft_plane(&wall.plane, None).unwrap();
        let slab = |y: f64| crate::box_solid(Vec3::new(-20.0, y, -5.0), Vec3::new(60.0, y + 2.0, 5.0)).unwrap();
        let (near, behind) = (slab(10.0), slab(13.0));
        for (degrees, travel, ends) in
            [(2.0_f64, 60.0, [1, 0]), (-2.0, 20.0, [1, 0]), (-2.0, 28.6, [1, 1]), (-2.0, 60.0, [0, 1]), (0.0, 60.0, [1, 0])]
        {
            let angle = degrees.to_radians();
            let lean = (angle != 0.0).then_some((&neutral, pull, angle));
            let (prism, faces, end) = wall_to_next(&wall.planes(travel, 2.0), lean, &[&near, &behind]).unwrap();
            let far = faces.iter().filter(|f| **f == WallFace::Far).count();
            let sides = |f: &usize| matches!(faces[*f], WallFace::Below | WallFace::Above);
            let tips = (0..prism.edge_count()).filter(|e| prism.topology().edge_faces(*e).iter().all(sides)).count();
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
    #[ignore = "scx PF11633: a prism cut at the next body with its ends given as faces"]
    fn a_drafted_wall_that_closes_before_a_body_or_at_its_start_is_no_wall_to_next() {
        let line = [Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0)];
        let wall = solidcraft_math::plane_geom::DirectedWall::new(line, Vec3::new(3.0, 4.0, 0.0), false).unwrap();
        let (neutral, pull) = wall.draft_section().draft_plane(&wall.plane, None).unwrap();
        let slab = |y: f64| crate::box_solid(Vec3::new(-20.0, y, -5.0), Vec3::new(80.0, y + 2.0, 5.0)).unwrap();
        let beyond = slab(40.0);
        let beside = crate::box_solid(Vec3::new(-20.0, 1.0, -0.1), Vec3::new(3.0, 3.0, 0.1)).unwrap();
        let lean = |degrees: f64| Some((&neutral, pull, degrees.to_radians()));
        let (_, _, end) = wall_to_next(&wall.planes(60.0, 2.0), lean(-2.0), &[&beyond]).unwrap();
        assert!(matches!(end, ToNextEnd::NoBody | ToNextEnd::Missed { .. }), "{end:?}");
        let (_, _, end) = wall_to_next(&wall.planes(60.0, 2.0), lean(-2.0), &[&beyond, &beside]).unwrap();
        assert!(matches!(end, ToNextEnd::Missed { .. }), "{end:?}");
        for degrees in [12.0, -12.0] {
            let e = wall_to_next(&wall.planes(60.0, 2.0), lean(degrees), &[&slab(10.0)]).unwrap_err();
            assert!(e.to_string().contains("closes the wall"), "{degrees}: {e}");
        }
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
        // Each edge with two uses, its chord (the run is straight): the record's edges read from
        // the port's exact edges (translation, no expected value changed).
        let shared: f64 = (0..joined.edge_count())
            .filter(|&e| crate::surfaces::use_faces(&joined, e).len() == 2)
            .filter_map(|e| {
                let (c, [t0, t1]) = joined.edge_exact(e)?;
                Some(c.point(t0).distance(c.point(t1)))
            })
            .sum();
        assert!((shared - 120.0).abs() < 1e-5, "{shared}");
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

    /// The strip x² + y² = 5², from -1/2 to 1/2 rad, 10 high: 5 × 1 × 10 = 50 in area. The plane
    /// x = 5 only touches it, along the line (5, 0, z) down its middle.
    fn strip() -> Body {
        extrude_sheet(&Plane::XY, &[vec![Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: -0.5, sweep: 1.0 }]], 0.0, 10.0).unwrap()
    }

    /// The plane x = `x` as a sheet over y -4…4, z 0…10: 80 in area.
    fn upright(x: f64) -> Body {
        wall_at(x, -4.0, 4.0, 0.0, 10.0)
    }

    #[test]
    fn a_surface_ending_on_a_tool_uses_its_exact_boundary() {
        // The arc spans -1/2 to 1/2 radians, so its exact middle is (5, 0).
        // Sweeping along z leaves a cylindrical sheet tangent to x = 5 at that
        // boundary middle. An odd number of display facets misses angle zero;
        // an even number includes it. Contact must keep the same single face.
        let sheet = extrude_sheet(&Plane::XY, &[vec![Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: -0.5, sweep: 1.0 }]], 0.0, 10.0).unwrap();
        let tool = SplitTool::Plane(Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let kept = cut_by(&sheet, &tool, TrimKeep::Side(Vec3::new(5.0, 0.0, 5.0)), false, "first", &mut Vec::new()).unwrap();
        assert_eq!(kept.face_count(), 1);
        assert!(kept.same(&sheet));
    }

    /// A strip and its tangent plane only touch, so a mutual trim cuts neither, whichever side or
    /// half is picked, with or without `extend`: the strip keeps 50 and the plane 80, one face
    /// each. (The exact split alone divides both along the line they touch at.)
    #[test]
    fn surfaces_that_only_touch_along_a_line_are_kept_whole() {
        let (strip, plane) = (strip(), upright(5.0));
        let on_strip =
            [Vec3::new(5.0 * 0.25_f64.det_cos(), 5.0 * 0.25_f64.det_sin(), 5.0), Vec3::new(5.0 * 0.25_f64.det_cos(), -5.0 * 0.25_f64.det_sin(), 5.0)];
        let on_plane = [Vec3::new(5.0, 2.0, 5.0), Vec3::new(5.0, -2.0, 5.0)];
        let sides = [Vec3::new(0.0, 0.0, 5.0), Vec3::new(10.0, 0.0, 5.0)];
        let mut wrong = Vec::new();
        for extend in [false, true] {
            for k in 0..2 {
                for (how, ks, kp) in [
                    ("side", TrimKeep::Side(sides[k]), TrimKeep::Side(sides[k])),
                    ("half", TrimKeep::Regions(&on_strip[k..=k]), TrimKeep::Regions(&on_plane[k..=k])),
                ] {
                    match mutual_trim(&strip, &plane, ks, kp, extend) {
                        Ok((s, p)) if rel(area(&s), 50.0) < 1e-9 && rel(area(&p), 80.0) < 1e-9 && s.face_count() == 1 && p.face_count() == 1 => {}
                        Ok((s, p)) => wrong.push(format!(
                            "{how} {k}, extend {extend}: {} in {} faces, {} in {} faces",
                            area(&s),
                            s.face_count(),
                            area(&p),
                            p.face_count()
                        )),
                        Err(e) => wrong.push(format!("{how} {k}, extend {extend}: {e}")),
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The plane moved 0.01 in, to x = 4.99, really crosses the strip: at the angles ±a,
    /// cos a = 4.99 / 5. The strip's cap beyond the plane is 5 × 2a × 10 = 100a, the rest
    /// 50 - 100a; the plane inside the cylinder is 2 × 5 sin a × 10 = 100 sin a, the rest
    /// 80 - 100 sin a.
    #[test]
    fn a_plane_just_past_tangency_still_cuts() {
        let (strip, plane) = (strip(), upright(4.99));
        let a = (4.99_f64 / 5.0).det_acos();
        let (cap, inside) = (100.0 * a, 100.0 * a.det_sin());
        let (beyond, before) = (Vec3::new(5.0, 0.0, 5.0), Vec3::new(5.0 * 0.4_f64.det_cos(), 5.0 * 0.4_f64.det_sin(), 5.0));
        let (within, outside) = (Vec3::new(4.99, 0.0, 5.0), Vec3::new(4.99, 3.0, 5.0));
        for extend in [false, true] {
            for (ks, kp, want_s, want_p) in [
                (TrimKeep::Side(beyond), TrimKeep::Side(within), cap, inside),
                (TrimKeep::Side(before), TrimKeep::Side(outside), 50.0 - cap, 80.0 - inside),
                (TrimKeep::Regions(&[beyond]), TrimKeep::Regions(&[within]), cap, inside),
            ] {
                let (s, p) = mutual_trim(&strip, &plane, ks, kp, extend).unwrap();
                assert!(rel(area(&s), want_s) < 1e-6 && rel(area(&p), want_p) < 1e-6, "{} {want_s}, {} {want_p}", area(&s), area(&p));
            }
        }
    }

    /// As [`surfaces_that_only_touch_along_a_line_are_kept_whole`], the strip being of two faces
    /// (split at z = 5), which mutual trim takes by its path for several faces: still 50 and 80.
    #[test]
    fn a_strip_of_two_faces_that_only_touches_a_plane_is_kept_whole() {
        let across = SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY });
        let (strip, plane) = (crate::split_faces(&strip(), &[0], &across).unwrap(), upright(5.0));
        assert_eq!(strip.face_count(), 2);
        let mut wrong = Vec::new();
        for extend in [false, true] {
            for side in [1.0, -1.0] {
                let on_strip = [Vec3::new(5.0 * 0.25_f64.det_cos(), side * 5.0 * 0.25_f64.det_sin(), 2.0)];
                let on_plane = [Vec3::new(5.0, side * 2.0, 2.0)];
                let off = Vec3::new(5.0 + 5.0 * side, 0.0, 5.0);
                for (how, ks, kp) in
                    [("side", TrimKeep::Side(off), TrimKeep::Side(off)), ("half", TrimKeep::Regions(&on_strip), TrimKeep::Regions(&on_plane))]
                {
                    match mutual_trim(&strip, &plane, ks, kp, extend) {
                        Ok((s, p)) if rel(area(&s), 50.0) < 1e-9 && rel(area(&p), 80.0) < 1e-9 && s.face_count() == 2 && p.face_count() == 1 => {}
                        Ok((s, p)) => wrong.push(format!(
                            "{how} {side}, extend {extend}: {} in {} faces, {} in {} faces",
                            area(&s),
                            s.face_count(),
                            area(&p),
                            p.face_count()
                        )),
                        Err(e) => wrong.push(format!("{how} {side}, extend {extend}: {e}")),
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The strip x² + y² = 100², from -1/2 to 1/2 rad, 100 high: 100 × 1 × 100 = 10000 in area.
    fn wide_strip() -> Body {
        extrude_sheet(&Plane::XY, &[vec![Seg2::Arc { center: Vec2::ZERO, radius: 100.0, start: -0.5, sweep: 1.0 }]], 0.0, 100.0).unwrap()
    }

    /// A strip over 100 mm in size that pokes only 5e-5 through a plane is cut: past [`ZONE`]
    /// (1e-5), though under a millionth of its size ([`touch_of`]). With d = 5e-5 the plane
    /// x = 100 - d meets it at the angles ±a, cos a = 1 - d / 100, so sin²(a / 2) = d / 200 and
    /// a = 2 asin √(d / 200), 0.001. The cap beyond is 100 × 2a × 100 = 20000a, 20 of the 10000;
    /// the plane (y -60…60, z 0…100: 12000) inside the cylinder is 2 × 100 sin a × 100. A strip
    /// of two faces (split at z = 50) is cut alike, by side and by region: the join of its faces
    /// crosses the cap, all within 5e-5 of the plane, and is no part of the cut.
    #[test]
    fn a_shallow_crossing_of_a_large_strip_is_a_cut() {
        let d = 5e-5_f64;
        let across = SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, 50.0), ..Plane::XY });
        let one = wide_strip();
        let two = crate::split_faces(&one, &[0], &across).unwrap();
        let plane = wall_at(100.0 - d, -60.0, 60.0, 0.0, 100.0);
        assert!(touch_of(&one) > d && d > ZONE, "{}", touch_of(&one));
        let a = 2.0 * (d / 200.0).sqrt().det_asin();
        let (cap, inside) = (20000.0 * a, 20000.0 * a.det_sin());
        let (beyond, before) = (Vec3::new(101.0, 0.0, 25.0), Vec3::new(90.0, 0.0, 25.0));
        let (within, outside) = (before, Vec3::new(100.0, 50.0, 25.0));
        let (on_cap, in_plane) = ([Vec3::new(100.0, 0.0, 25.0)], [Vec3::new(100.0 - d, 0.0, 25.0)]);
        for (strip, faces) in [(&one, 1), (&two, 2)] {
            assert_eq!(strip.face_count(), faces);
            for extend in [false, true] {
                for (ks, kp, want_s, want_p) in [
                    (TrimKeep::Side(beyond), TrimKeep::Side(within), cap, inside),
                    (TrimKeep::Side(before), TrimKeep::Side(outside), 10000.0 - cap, 12000.0 - inside),
                    (TrimKeep::Regions(&on_cap), TrimKeep::Regions(&in_plane), cap, inside),
                ] {
                    let (s, p) = mutual_trim(strip, &plane, ks, kp, extend).unwrap();
                    let (s, p) = (area(&s), area(&p));
                    assert!(rel(s, want_s) < 1e-6 && rel(p, want_p) < 1e-6, "{faces} faces, extend {extend}: {s} {want_s}, {p} {want_p}");
                }
            }
        }
    }

    /// The shallow crossing of [`a_shallow_crossing_of_a_large_strip_is_a_cut`] where the strip
    /// has joins already: it comes split along the plane x = 100 - 5e-5, in three faces (the cap
    /// and the two beside it), so the plane cuts no face and runs along two joins. It parts the
    /// strip there all the same: the cap, 20000a, or the two faces beside it, 10000 - 20000a.
    #[test]
    fn a_shallow_crossing_along_joins_is_a_cut() {
        let d = 5e-5_f64;
        let cut = SplitTool::Plane(Plane::new(Vec3::new(100.0 - d, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let strip = crate::split_faces(&wide_strip(), &[0], &cut).unwrap();
        assert_eq!(strip.face_count(), 3);
        let plane = wall_at(100.0 - d, -60.0, 60.0, 0.0, 100.0);
        let cap = 20000.0 * 2.0 * (d / 200.0).sqrt().det_asin();
        let on_cap = [Vec3::new(100.0, 0.0, 25.0)];
        let in_plane = TrimKeep::Side(Vec3::new(90.0, 0.0, 25.0));
        for extend in [false, true] {
            for (keep, want, faces) in [
                (TrimKeep::Side(Vec3::new(101.0, 0.0, 25.0)), cap, 1),
                (TrimKeep::Side(Vec3::new(90.0, 0.0, 25.0)), 10000.0 - cap, 2),
                (TrimKeep::Regions(&on_cap), cap, 1),
            ] {
                let (s, _) = mutual_trim(&strip, &plane, keep, in_plane, extend).unwrap();
                assert!(rel(area(&s), want) < 1e-6 && s.face_count() == faces, "extend {extend}: {} {want}, {} faces", area(&s), s.face_count());
            }
        }
    }

    /// A join counts as on the tool within its own accuracy, where that is coarser than [`ZONE`]
    /// (as an import states it), and no farther, at any size. A flat sheet, x -5s…5s by y 0…10s,
    /// is split at x = 0 and trimmed by the plane x = d, keeping the region left of the join. With
    /// the join on the tool the cut parts the sheet there, which leaves 50s². With it off the
    /// tool, the join stays inside the region, which runs on to the plane: 50s² + 10sd.
    #[test]
    fn a_join_counts_as_on_the_tool_within_its_own_accuracy() {
        let mut wrong = Vec::new();
        for s in [1.0, 100.0] {
            let sheet = rect(&Plane::XY, -5.0 * s, 0.0, 5.0 * s, 10.0 * s);
            let at = |x: f64| SplitTool::Plane(Plane::new(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
            let exact = crate::split_faces(&sheet, &[0], &at(0.0)).unwrap();
            assert_eq!(exact.face_count(), 2);
            let coarse = exact.with_stated_tolerance(1e-3).unwrap();
            for (what, x, d, on) in [
                ("exact", &exact, 5e-4, false),
                ("stated 1e-3", &coarse, 5e-4, true),
                ("stated 1e-3", &coarse, 9e-4, true),
                ("stated 1e-3", &coarse, 1.1e-3, false),
            ] {
                let side = ToolSide::of(&at(d), x).unwrap();
                let brep = x.scx().unwrap();
                let held = side.holds_edge(brep.edges().find(|e| e.uses().len() == 2).unwrap()).unwrap();
                if held != if on { Held::On } else { Held::Off } {
                    wrong.push(format!("size {s}, {what}, {d} off: the join is {held:?}"));
                }
                let plane = wall_at(d, -s, 11.0 * s, -5.0 * s, 5.0 * s);
                let left = [Vec3::new(-2.5 * s, 5.0 * s, 0.0)];
                let above = TrimKeep::Side(Vec3::new(0.0, 5.0 * s, 4.0 * s));
                let want = 50.0 * s * s + if on { 0.0 } else { 10.0 * s * d };
                match mutual_trim(x, &plane, TrimKeep::Regions(&left), above, false) {
                    Ok((kept, _)) if (area(&kept) - want).abs() < 0.01 * 10.0 * s * d => {}
                    Ok((kept, _)) => wrong.push(format!("size {s}, {what}, {d} off: {} for {want}", area(&kept))),
                    Err(e) => wrong.push(format!("size {s}, {what}, {d} off: {e}")),
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The same strip at exact tangency, the plane x = 100, is kept whole, and so is the plane:
    /// 10000 and 12000, whichever half is picked.
    #[test]
    fn a_large_strip_that_only_touches_a_plane_is_kept_whole() {
        let (strip, plane) = (wide_strip(), wall_at(100.0, -60.0, 60.0, 0.0, 100.0));
        for extend in [false, true] {
            for y in [20.0, -20.0] {
                let on_strip = [Vec3::new((100.0_f64 * 100.0 - y * y).sqrt(), y, 50.0)];
                let on_plane = [Vec3::new(100.0, y, 50.0)];
                let (s, p) = mutual_trim(&strip, &plane, TrimKeep::Regions(&on_strip), TrimKeep::Regions(&on_plane), extend).unwrap();
                assert!(rel(area(&s), 10000.0) < 1e-9 && rel(area(&p), 12000.0) < 1e-9, "{} {}", area(&s), area(&p));
                assert_eq!((s.face_count(), p.face_count()), (1, 1));
            }
        }
    }

    /// A contact that is tangent but crosses is a cut: the sheet y = 5 (x / 50)³, x -50…50 (the
    /// cubic with x -50, -50/3, 50/3, 50 and y -5, 5, -5, 5), 100 high, has its inflection on the
    /// plane y = 0 and runs along it there. Each half is 100 × 50 ∫₀¹ √(1 + k²s⁴) ds with
    /// k = 3 × 5 / 50 = 0.3, by the binomial series
    /// 1 + k²/10 - k⁴/72 + k⁶/208 - 5k⁸/2176 + 7k¹⁰/5376 (the next term is under 1e-9). The plane,
    /// x -40…40 by z 10…90, is cut in two of 40 × 80 = 3200. The two are one within [`ZONE`] for
    /// 5 (|x| / 50)³ ≤ 1e-5, |x| ≤ 0.63, so the cut may lie anywhere there; the halves together
    /// are the whole. That the plane's halves leave the cut on their sides is read there, not
    /// proved: a fast trim tells it, and a certified one is refused with its place.
    #[test]
    fn a_tangent_contact_at_an_inflection_is_a_cut() {
        let cubic =
            Seg2::Cubic { p0: Vec2::new(-50.0, -5.0), p1: Vec2::new(-50.0 / 3.0, 5.0), p2: Vec2::new(50.0 / 3.0, -5.0), p3: Vec2::new(50.0, 5.0) };
        let sheet = extrude_sheet(&Plane::XY, &[vec![cubic]], 0.0, 100.0).unwrap();
        let plane = rect(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), -40.0, 10.0, 40.0, 90.0);
        let k2 = 0.09_f64;
        let series =
            1.0 + k2 / 10.0 - k2 * k2 / 72.0 + k2 * k2 * k2 / 208.0 - 5.0 * k2 * k2 * k2 * k2 / 2176.0 + 7.0 * k2 * k2 * k2 * k2 * k2 / 5376.0;
        let near = 50.0 * (ZONE / 5.0).det_cbrt();
        let mut whole = [0.0; 2];
        for side in [1.0, -1.0] {
            // The sheet is above the plane at x > 0, below it at x < 0.
            let on_sheet = Vec3::new(40.0 * side, 2.56 * side, 50.0);
            let on_plane = Vec3::new(30.0 * side, 0.0, 50.0);
            let trim = || trim_telling(&sheet, &plane, TrimKeep::Side(on_sheet), TrimKeep::Side(on_plane));
            let (s, p, told) = crate::with_rigor(crate::rigor::Rigor::Fast, trim).unwrap();
            assert!(!told.is_empty() && told.iter().all(|u| !u.of_first && u.at.at.point.is_some_and(|[x, ..]| x.abs() < near)), "{told:?}");
            let e = trim().unwrap_err();
            assert!(e.to_string().contains("could not be proved between them") && e.location().is_some(), "{e}");
            assert!((area(&s) - 5000.0 * series).abs() < 100.0 * near, "{side}: {} {}", area(&s), 5000.0 * series);
            assert!((area(&p) - 3200.0).abs() < 80.0 * near, "{side}: {}", area(&p));
            whole = [whole[0] + area(&s), whole[1] + area(&p)];
        }
        assert!(rel(whole[0], 10000.0 * series) < 1e-6 && rel(whole[1], 6400.0) < 1e-6, "{whole:?}");
    }

    /// A sheet cut by several others in turn (#41914). A V over (-10, 10), (0, 0), (10, 10), 10
    /// high, cut along y = 5 and x = 1: the first leaves the tops of both legs, 5√2 long each, the
    /// second crosses the right leg at (1, 1), below them. A point on the left top keeps that top
    /// alone, whichever cut is first: the second passes by what the first left, whose right top
    /// lies on its other side.
    #[test]
    fn a_part_the_next_sheet_passes_by_keeps_its_side_of_it() {
        let mutual_trim_part = |part: &Body, sheet: &Body, tool: &Body, keep: TrimKeep, keep_tool: TrimKeep| {
            let (cut, apart, left, unproved) = mutual_trim_part_telling(part, sheet, tool, keep, keep_tool, false, ShortSides::Every)?;
            assert!(unproved.is_empty(), "{unproved:?}");
            Ok::<_, KernelError>((cut, apart, left))
        };
        let legs = [[-10.0, 10.0], [0.0, 0.0], [10.0, 10.0]].map(|[x, y]| Vec2::new(x, y));
        let chain = legs.windows(2).map(|p| Seg2::Line { a: p[0], b: p[1] }).collect();
        let v = extrude_sheet(&Plane::XY, &[chain], 0.0, 10.0).unwrap();
        let across = rect(&Plane { origin: Vec3::new(0.0, 5.0, 0.0), x: Vec3::X, y: Vec3::Z }, -20.0, 0.0, 20.0, 10.0);
        let along = rect(&Plane { origin: Vec3::new(1.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z }, -20.0, 0.0, 20.0, 10.0);
        let keep = TrimKeep::Side(Vec3::new(-8.0, 8.0, 5.0));
        let whatever = TrimKeep::Side(Vec3::new(15.0, 15.0, 5.0));
        for tools in [[&across, &along], [&along, &across]] {
            let mut part = v.clone();
            for tool in tools {
                let (cut, apart, _) = mutual_trim_part(&part, &v, tool, keep, whatever).unwrap();
                assert!(!apart, "the V reaches both");
                part = cut;
            }
            let want = 50.0 * 2.0_f64.sqrt();
            assert!((area(&part) - want).abs() < 1e-9 * want && part.face_count() == 1, "{}", area(&part));
            assert_eq!(part.history().unwrap().faces.len(), 1);
        }
        // The part left of y = 5 lies on one side of x = 1: a point on the other keeps nothing.
        let (tops, ..) = mutual_trim_part(&v, &v, &across, TrimKeep::Regions(&[Vec3::new(-8.0, 8.0, 5.0)]), whatever).unwrap();
        assert!(mutual_trim_part(&tops, &v, &along, TrimKeep::Side(Vec3::new(8.0, 8.0, 5.0)), whatever).is_err());
        // A sheet the V itself doesn't reach is refused, not passed by.
        let far = rect(&Plane { origin: Vec3::new(0.0, 30.0, 0.0), x: Vec3::X, y: Vec3::Z }, -20.0, 0.0, 20.0, 10.0);
        let e = mutual_trim_part(&tops, &v, &far, keep, whatever).unwrap_err().to_string();
        assert_eq!(e, "invalid input: the first surface does not reach the other one: extend it to meet");
    }

    /// Four strips, 1 high, on the polyline (-1, 0) (0, 1) (-1, 2) (0, 3) (2, 4), its x times
    /// `flip`: the first three of length √2 on one side of x = 0, the last of √5 on the other. The
    /// joins at y = 1 and y = 3 both lie on x = 0, but only the second parts the sides.
    fn zigzag(flip: f64) -> Body {
        let at = [(-1.0, 0.0), (0.0, 1.0), (-1.0, 2.0), (0.0, 3.0), (2.0, 4.0)].map(|(x, y)| Vec2::new(flip * x, y));
        let chain = at.windows(2).map(|p| Seg2::Line { a: p[0], b: p[1] }).collect();
        extrude_sheet(&Plane::XY, &[chain], 0.0, 1.0).unwrap()
    }

    /// A join where the faces only touch the tool from one side is no part of the cut, though the
    /// surface really crosses it at another join: a pick on the first strip keeps all three on its
    /// side, 3√2, and one on the last strip √5, whichever way the surface and the tool face.
    #[test]
    fn a_join_that_only_touches_the_tool_does_not_part_a_region() {
        let tools = [wall_at(0.0, -1.0, 5.0, -1.0, 2.0), rect(&Plane::new(Vec3::ZERO, Vec3::Z, Vec3::Y).unwrap(), -1.0, -1.0, 2.0, 5.0)];
        let (three, last) = (3.0 * 2.0_f64.sqrt(), 5.0_f64.sqrt());
        let mut wrong = Vec::new();
        for flip in [1.0, -1.0] {
            let x = zigzag(flip);
            assert_eq!(x.face_count(), 4);
            for (k, tool) in tools.iter().enumerate() {
                let picks = [(Vec3::new(-0.5 * flip, 0.5, 0.5), three), (Vec3::new(-0.5 * flip, 2.5, 0.5), three), (Vec3::new(flip, 3.5, 0.5), last)];
                for (at, want) in picks {
                    for (how, keep) in [("region", TrimKeep::Regions(&[at])), ("side", TrimKeep::Side(at))] {
                        match meet(&x, tool, true, keep, "first") {
                            Ok(Meet::Cut(kept)) if rel(area(&kept), want) < 1e-9 => {}
                            Ok(Meet::Cut(kept)) => wrong.push(format!("flip {flip}, tool {k}, {how} at {at:?}: {} for {want}", area(&kept))),
                            Ok(_) => wrong.push(format!("flip {flip}, tool {k}, {how} at {at:?}: not cut")),
                            Err(e) => wrong.push(format!("flip {flip}, tool {k}, {how} at {at:?}: {e}")),
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A tangent contact and a real crossing on one surface: the sheet x = `flip` y²(y - 1), y from
    /// -1 to 2, 1 high (a cubic with y -1, 0, 1, 2 and x -2, 3, -4, 4), touches the plane x = 0
    /// along y = 0 from one side and crosses it along y = 1. A pick on either side of the touch
    /// keeps all of y -1…1, whether the split has an edge along the touch or not; one past the
    /// crossing keeps y 1…2. The plane, y -0.9…1.9 by z 0.1…0.9, is cut by the sheet alike: 1.9 or
    /// 0.9 by 0.8. The areas are the arc lengths, ∫ √(1 + (3y² - 2y)²) dy, by Simpson's
    /// rule. The sheet is one face, and then two, split at half its height. Keep this when scx
    /// PF6582 makes a touch no cut: joins a surface already has still need it. Of the plane, that both
    /// pieces beside the touch are on one side is read, not proved: a pick there is told by a fast trim
    /// and refused by a certified one, and one past the crossing hangs on no such side.
    #[test]
    fn a_touch_beside_a_real_crossing_does_not_part_a_region() {
        let length = |a: f64, b: f64| {
            let speed = |y: f64| (1.0 + (3.0 * y * y - 2.0 * y) * (3.0 * y * y - 2.0 * y)).sqrt();
            let (n, h) = (2000, (b - a) / 2000.0);
            (0..=n).map(|k| if k == 0 || k == n { 1.0 } else if k % 2 == 1 { 4.0 } else { 2.0 } * speed(a + h * f64::from(k))).sum::<f64>() * h / 3.0
        };
        let (before, past) = (length(-1.0, 1.0), length(1.0, 2.0));
        let across = SplitTool::Plane(Plane { origin: Vec3::new(0.0, 0.0, 0.5), ..Plane::XY });
        let plane = wall_at(0.0, -0.9, 1.9, 0.1, 0.9);
        let mut wrong = Vec::new();
        for flip in [1.0, -1.0] {
            let p = |x: f64, y: f64| Vec2::new(flip * x, y);
            let cubic = Seg2::Cubic { p0: p(-2.0, -1.0), p1: p(3.0, 0.0), p2: p(-4.0, 1.0), p3: p(4.0, 2.0) };
            let one = extrude_sheet(&Plane::XY, &[vec![cubic]], 0.0, 1.0).unwrap();
            let two = crate::split_faces(&one, &[0], &across).unwrap();
            for (faces, x) in [(1, &one), (2, &two)] {
                assert_eq!(x.face_count(), faces);
                for (y, want) in [(-0.5, before), (0.5, before), (1.5, past)] {
                    let at = [Vec3::new(flip * y * y * (y - 1.0), y, 0.25)];
                    let on_plane = [Vec3::new(0.0, y, 0.25)];
                    let want_plane = 0.8 * if y < 1.0 { 1.9 } else { 0.9 };
                    let trim = || trim_telling(x, &plane, TrimKeep::Regions(&at), TrimKeep::Regions(&on_plane));
                    match trim() {
                        Ok((_, _, told)) if y > 1.0 && told.is_empty() => {}
                        Err(e) if y < 1.0 && e.location().is_some() && e.to_string().contains("could not be proved between them") => {}
                        r => wrong.push(format!("flip {flip}, {faces} faces, y {y}, certified: {:?}", r.map(|r| r.2))),
                    }
                    match crate::with_rigor(crate::rigor::Rigor::Fast, trim) {
                        Ok((_, _, told)) if told.is_empty() != (y > 1.0) || told.iter().any(|u| u.at.at.point.is_none_or(|p| p[1].abs() > 0.05)) => {
                            wrong.push(format!("flip {flip}, {faces} faces, y {y}: told {told:?}"));
                        }
                        Ok((kept, p, _)) if rel(area(&kept), want) < 1e-5 && rel(area(&p), want_plane) < 1e-5 => {}
                        Ok((kept, p, _)) => {
                            wrong.push(format!("flip {flip}, {faces} faces, y {y}: {} for {want}, {} for {want_plane}", area(&kept), area(&p)));
                        }
                        Err(e) => wrong.push(format!("flip {flip}, {faces} faces, y {y}: {e}")),
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Two joins on the tool, the faces between them on one side: which parts is told by the faces,
    /// not by how near the join is. A join whose gap can't be decided against its zone is neither
    /// on the tool nor off it.
    #[test]
    fn a_gap_that_straddles_the_zone_is_neither_on_nor_off() {
        let by = |lower: f64, upper: f64| Held::by(scx_surface::Bracket::new(lower, upper).unwrap(), ZONE);
        assert_eq!(by(0.0, 0.5 * ZONE), Held::On);
        assert_eq!(by(0.0, ZONE), Held::On);
        assert_eq!(by(0.9 * ZONE, 1.1 * ZONE), Held::Unsure);
        assert_eq!(by(1.1 * ZONE, 2.0 * ZONE), Held::Off);
    }

    /// The sides of pieces in a row, each sharing an edge with the next.
    #[test]
    fn pieces_part_only_between_the_two_sides() {
        use PieceSide::{Ahead, Behind, On, Unsure};
        const A: SideReach = SideReach::Ahead;
        const B: SideReach = SideReach::Behind;
        const W: SideReach = SideReach::Within;
        let unsure = |lean| SideReach::Unsure { lean };
        let row = |reach: &[SideReach]| {
            let meets: Vec<[usize; 2]> = (1..reach.len()).map(|k| [k - 1, k]).collect();
            sides_of(reach, &meets)
        };
        // Three on one side and one past it: one crossing, whatever touches between.
        assert_eq!(row(&[B, B, B, A]), vec![Behind, Behind, Behind, Ahead]);
        // Pieces within the zone go with the one side beside them, or stand between two.
        assert_eq!(row(&[B, W, W, B, A]), vec![Behind, Behind, Behind, Behind, Ahead]);
        assert_eq!(row(&[B, W, W, A]), vec![Behind, On, On, Ahead]);
        assert_eq!(row(&[A, W]), vec![Ahead, Ahead]);
        assert_eq!(row(&[W, W]), vec![On, On]);
        // One just as far as the zone: no matter where all beside it lie on the side it leans to;
        // else what parts depends on it, and its side is not told.
        assert_eq!(row(&[B, unsure(Some(false)), B]), vec![Behind, Behind, Behind]);
        assert_eq!(row(&[B, unsure(Some(false)), A]), vec![Behind, Unsure, Ahead]);
        assert_eq!(row(&[B, unsure(Some(true))]), vec![Behind, Unsure]);
        assert_eq!(row(&[W, B, unsure(None)]), vec![Behind, Behind, Unsure]);
        // A zone that may be either of two: a side only where both give it.
        assert_eq!(either_zone(A, A), A);
        assert_eq!(either_zone(A, W), unsure(Some(true)));
        assert_eq!(either_zone(B, unsure(Some(false))), unsure(Some(false)));
        assert_eq!(either_zone(W, W), W);
        // An edge beside a side that is not told may part or join; the rest is as it was.
        let told = row(&[B, A, unsure(Some(true)), W, B]);
        assert_eq!(told, vec![Behind, Ahead, Unsure, Unsure, Behind]);
        let joins: Vec<Join> = told.windows(2).map(|p| Join::of(p.first(), p.get(1))).collect();
        assert_eq!(joins, vec![Join::Parts, Join::Unsure, Join::Unsure, Join::Unsure]);
    }

    /// A clean cut far from a coarse join does not hang on it. The strips, 1 high, on (-5, 0)
    /// (5, 2) (d, 4) (-5, 8), their edges stated good to 1e-3 mm, against x = 0: the first is cut
    /// at y = 1, and the last just past the join at x = d, as far off the plane as that join's
    /// accuracy or a little to either side. A pick on the first strip's left keeps half of it, √26,
    /// for every d. The join's own neighbours are kept as they were or refused with the place.
    #[test]
    fn a_clean_cut_does_not_hang_on_a_coarse_join_elsewhere() {
        let plane = wall_at(0.0, -1.0, 9.0, -1.0, 2.0);
        for d in [1e-3, 1e-3 * (1.0 + 1e-7), 1e-3 * (1.0 - 1e-7), 0.9e-3, 1.1e-3] {
            let at = [(-5.0, 0.0), (5.0, 2.0), (d, 4.0), (-5.0, 8.0)].map(|(x, y)| Vec2::new(x, y));
            let chain = at.windows(2).map(|p| Seg2::Line { a: p[0], b: p[1] }).collect();
            let x = extrude_sheet(&Plane::XY, &[chain], 0.0, 1.0).unwrap().with_stated_tolerance(1e-3).unwrap();
            match meet(&x, &plane, true, TrimKeep::Regions(&[Vec3::new(-2.5, 0.5, 0.5)]), "first").unwrap() {
                Meet::Cut(kept) => assert!(rel(area(&kept), 26.0_f64.sqrt()) < 1e-6, "{d}: {}", area(&kept)),
                _ => panic!("{d}: not cut"),
            }
            let middle = 26.0_f64.sqrt() + 29.0_f64.sqrt();
            match meet(&x, &plane, true, TrimKeep::Regions(&[Vec3::new(2.5, 1.5, 0.5)]), "first") {
                Ok(Meet::Cut(kept)) => assert!((area(&kept) - middle).abs() < 3.0 * d, "{d}: {} for {middle}", area(&kept)),
                Ok(_) => panic!("{d}: not cut"),
                Err(e) => assert!(e.to_string().contains("can't be told") && e.to_string().contains('('), "{d}: {e}"),
            }
        }
    }

    /// A join exactly as far from the tool as its zone allows: a flat sheet split at x = 0, the
    /// plane at x = d with d the zone (1e-5, or 1e-3 stated on the edges). Whether the strip between
    /// them is a piece of its own can't be told there, so a pick on the left keeps the left half
    /// (50), with that strip (50 + 10d), or is refused with the place: never anything else. A
    /// thousandth of the zone to either side it is decided.
    #[test]
    fn a_join_exactly_at_its_zone_is_decided_or_refused_with_the_place() {
        let at = |x: f64| SplitTool::Plane(Plane::new(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let exact = crate::split_faces(&rect(&Plane::XY, -5.0, 0.0, 5.0, 10.0), &[0], &at(0.0)).unwrap();
        let coarse = exact.with_stated_tolerance(1e-3).unwrap();
        for (x, zone) in [(&exact, ZONE), (&coarse, 1e-3)] {
            for (d, on) in [(zone, None), (zone * 0.998, Some(true)), (zone * 1.002, Some(false))] {
                let plane = wall_at(d, -1.0, 11.0, -5.0, 5.0);
                let left = [Vec3::new(-2.5, 5.0, 0.0)];
                let (half, more) = (50.0, 50.0 + 10.0 * d);
                let is = |b: &Body, want: f64| (area(b) - want).abs() < 0.01 * 10.0 * d;
                match (meet(x, &plane, true, TrimKeep::Regions(&left), "first"), on) {
                    (Ok(Meet::Cut(b)), None) => assert!(is(&b, half) || is(&b, more), "{d}: {}", area(&b)),
                    (Ok(Meet::Cut(b)), Some(on)) => assert!(is(&b, if on { half } else { more }), "{d}: {}", area(&b)),
                    (Ok(_), _) => panic!("{d}: not cut"),
                    (Err(e), None) => assert!(e.to_string().contains("can't be told") && e.to_string().contains("at ("), "{d}: {e}"),
                    (Err(e), _) => panic!("{d}: {e}"),
                }
            }
        }
    }

    /// The seam of a closed tube is no part of a cut beside it, in the path for one face too: the
    /// tube of radius 5, 10 high, its seam along (5, 0, z), cut by x = 4.99. The cap beyond is
    /// 100a, cos a = 4.99 / 5, though the seam runs up its middle, 0.01 from the plane.
    #[test]
    fn a_seam_beside_the_cut_does_not_part_a_region() {
        let circle = vec![Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        assert_eq!(tube.face_count(), 1);
        let plane = wall_at(4.99, -6.0, 6.0, -1.0, 11.0);
        let a = (4.99_f64 / 5.0).det_acos();
        for (at, want) in [(Vec3::new(5.0, 0.0, 5.0), 100.0 * a), (Vec3::new(-5.0, 0.0, 5.0), 100.0 * (PI - a))] {
            let (kept, _) = mutual_trim(&tube, &plane, TrimKeep::Regions(&[at]), TrimKeep::Side(Vec3::new(4.99, 5.5, 5.0)), false).unwrap();
            assert!(rel(area(&kept), want) < 1e-6, "{} {want}", area(&kept));
        }
    }

    /// A tool that cuts the surface through in one place and ends inside it in another leaves a
    /// piece on both its sides, which no point of it can tell: refused, as where it ends inside the
    /// surface and cuts nothing. The surface is a U: legs x 0…2 and 8…10, up to y = 10 from a base
    /// y 0…1. The tool is a spline wall near y = 5 from x = -1 to 9, right through the first leg
    /// and half-way into the second.
    #[test]
    fn a_tool_that_ends_inside_one_leg_of_a_surface_is_refused() {
        let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (8.0, 10.0), (8.0, 1.0), (2.0, 1.0), (2.0, 10.0), (0.0, 10.0)];
        let u = patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners.map(|(x, y)| Vec2::new(x, y))), holes: vec![] }).unwrap();
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let wave = |end: f64| {
            let third = (end + 1.0) / 3.0;
            let c = Seg2::Cubic { p0: p(-1.0, 5.0), p1: p(-1.0 + third, 5.5), p2: p(end - third, 4.5), p3: p(end, 5.0) };
            extrude_sheet(&Plane::XY, &[vec![c]], -2.0, 2.0).unwrap()
        };
        let base = TrimKeep::Side(Vec3::new(5.0, 0.5, 0.0));
        assert!(matches!(meet(&u, &wave(11.0), true, base, "first"), Ok(Meet::Cut(_))), "right across both legs");
        match meet(&u, &wave(9.0), true, base, "first") {
            Err(e) => {
                let e = e.to_string();
                assert!(e.contains("doesn't reach across") && e.contains("ends inside the part at (") && !e.contains("round"), "{e}");
            }
            Ok(Meet::Cut(kept)) => panic!("cut, {} kept", area(&kept)),
            Ok(_) => panic!("not cut"),
        }
    }

    /// Three strips, y -0.5…0.5, on the x, z polyline (0.5, -1) (0.5, 1) (2, 1) (2, `end`): 2, 1.5
    /// and 1 - `end` in area.
    fn round_the_end(end: f64) -> Body {
        let at = [(0.5, -1.0), (0.5, 1.0), (2.0, 1.0), (2.0, end)].map(|(x, z)| Vec2::new(x, z));
        let chain = at.windows(2).map(|p| Seg2::Line { a: p[0], b: p[1] }).collect();
        let x = extrude_sheet(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), &[chain], -0.5, 0.5).unwrap();
        assert_eq!(x.face_count(), 3);
        assert!(rel(area(&x), 4.5 - end) < 1e-12, "{}", area(&x));
        x
    }

    /// Adds to `wrong` each of `picks` (what to keep, and its area) that `x` cut by `tool` does
    /// not keep.
    fn check_picks(x: &Body, tool: &Body, picks: &[(TrimKeep, f64)], wrong: &mut Vec<String>) {
        for (keep, want) in picks {
            match meet(x, tool, true, *keep, "first") {
                Ok(Meet::Cut(kept)) if rel(area(&kept), *want) < 1e-9 => {}
                Ok(Meet::Cut(kept)) => wrong.push(format!("{keep:?}: {} for {want}", area(&kept))),
                Ok(_) => wrong.push(format!("{keep:?}: not cut")),
                Err(e) => wrong.push(format!("{keep:?}: {e}")),
            }
        }
    }

    /// A tool that ends: the bilinear patch z = 0, x 0…1, y -2…2, cuts the first strip of
    /// [`round_the_end`] through, and the surface passes round its end at x = 1. So the upper half
    /// of that strip hangs together with all the rest, 3.5 - `end`, whichever side of z = 0 the
    /// last strip ends on, and the lower half (1) is by itself. The offset from the patch's nearest
    /// point has both signs on the last strip, which nothing cuts: a point there below z = 0 asks
    /// for a side that can't be told, and is refused with the place.
    #[test]
    fn a_surface_that_passes_round_the_tools_end_is_one_region_there() {
        let tool = bilinear([[0.0, -2.0, 0.0], [1.0, -2.0, 0.0], [0.0, 2.0, 0.0], [1.0, 2.0, 0.0]]);
        let (above, below) = (Vec3::new(0.5, 0.0, 0.5), Vec3::new(0.5, 0.0, -0.5));
        let mut wrong = Vec::new();
        for end in [-3.0, -0.5] {
            let x = round_the_end(end);
            let far = Vec3::new(2.0, 0.0, end + 0.25);
            assert!(ToolSide::of(&SplitTool::Face { body: &tool, face: 0 }, &x).unwrap().may_stop_short().unwrap());
            check_picks(
                &x,
                &tool,
                &[
                    (TrimKeep::Regions(&[above]), 3.5 - end),
                    (TrimKeep::Regions(&[far]), 3.5 - end),
                    (TrimKeep::Regions(&[below]), 1.0),
                    (TrimKeep::Side(above), 3.5 - end),
                    (TrimKeep::Side(below), 1.0),
                ],
                &mut wrong,
            );
            match meet(&x, &tool, true, TrimKeep::Side(far), "first") {
                Err(e) if e.to_string().contains("can't be told") && e.to_string().contains("(2, 0, ") => {}
                Err(e) => wrong.push(format!("side at {far:?}: {e}")),
                Ok(Meet::Cut(kept)) => wrong.push(format!("side at {far:?}: {} kept", area(&kept))),
                Ok(_) => wrong.push(format!("side at {far:?}: not cut")),
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The same with a true plane, which runs on past its face: it cuts the last strip too, at
    /// z = 0. Between the cuts lie 1 + 1.5 + 1, below them 1 and -`end`.
    #[test]
    fn a_plane_cuts_where_a_patch_would_be_passed_round() {
        let tool = rect(&Plane::XY, 0.0, -2.0, 1.0, 2.0);
        let mut wrong = Vec::new();
        for end in [-3.0, -0.5] {
            let (above, below, far) = (Vec3::new(0.5, 0.0, 0.5), Vec3::new(0.5, 0.0, -0.5), Vec3::new(2.0, 0.0, end + 0.25));
            check_picks(
                &round_the_end(end),
                &tool,
                &[
                    (TrimKeep::Regions(&[above]), 3.5),
                    (TrimKeep::Regions(&[below]), 1.0),
                    (TrimKeep::Regions(&[far]), -end),
                    (TrimKeep::Side(above), 3.5),
                    (TrimKeep::Side(below), 1.0 - end),
                    (TrimKeep::Side(far), 1.0 - end),
                ],
                &mut wrong,
            );
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Round the tool's end and back to it: the patch z = 0, x 0…1, of
    /// [`a_surface_that_passes_round_the_tools_end_is_one_region_there`]. The strips on (0.25, -1)
    /// (0.25, 1) (2, 1) (2, -1) (0.75, -1) (0.75, 0.5) cross it at x = 0.25 and again at x = 0.75, both
    /// times upwards: three regions, 1, 1 + 1.75 + 2 + 1.25 + 1 = 7 and 0.5. The middle one leaves the
    /// first cut above the patch and comes to the second from below, so a side pick is refused.
    /// Closed, (0.5, -1) (0.5, 1) (2, 1) (2, -1), the patch only slits the surface, and that is
    /// refused with the place of the cut.
    #[test]
    fn a_surface_that_comes_back_to_the_tool_round_its_end() {
        let tool = bilinear([[0.0, -2.0, 0.0], [1.0, -2.0, 0.0], [0.0, 2.0, 0.0], [1.0, 2.0, 0.0]]);
        let sheet = |at: &[(f64, f64)]| {
            let chain = at.windows(2).map(|p| Seg2::Line { a: Vec2::new(p[0].0, p[0].1), b: Vec2::new(p[1].0, p[1].1) }).collect();
            extrude_sheet(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), &[chain], -0.5, 0.5).unwrap()
        };
        let x = sheet(&[(0.25, -1.0), (0.25, 1.0), (2.0, 1.0), (2.0, -1.0), (0.75, -1.0), (0.75, 0.5)]);
        let (first, middle, last) = (Vec3::new(0.25, 0.0, -0.5), Vec3::new(2.0, 0.0, 0.25), Vec3::new(0.75, 0.0, 0.25));
        let mut wrong = Vec::new();
        let picks = [(TrimKeep::Regions(&[first]), 1.0), (TrimKeep::Regions(&[middle]), 7.0), (TrimKeep::Regions(&[last]), 0.5)];
        check_picks(&x, &tool, &picks, &mut wrong);
        assert!(wrong.is_empty(), "{wrong:#?}");
        let refusal = |x: &Body, keep: TrimKeep| match meet(x, &tool, true, keep, "first") {
            Err(e) => e.to_string(),
            Ok(_) => panic!("not refused"),
        };
        for at in [first, middle, last] {
            let e = refusal(&x, TrimKeep::Side(at));
            assert!(e.contains("can't be told: it passes round") && e.contains("the piece at ("), "{e}");
        }
        let closed = sheet(&[(0.5, -1.0), (0.5, 1.0), (2.0, 1.0), (2.0, -1.0), (0.5, -1.0)]);
        for keep in [TrimKeep::Side(Vec3::new(0.5, 0.0, 0.5)), TrimKeep::Regions(&[Vec3::new(0.5, 0.0, 0.5)])] {
            let e = refusal(&closed, keep);
            assert!(e.contains("(0.5, 0, 0)") && e.contains("hang together round"), "{e}");
        }
    }

    /// A sheet of the body that the tool's end keeps it from cutting has no side of it. The patch z =
    /// 0, x 0…1, y -2…2, cuts the strip x = 0.5, y -0.5…0.5, z -1…1 in halves of 1; the sheet beside
    /// it, y 0.6…1, on the x, z polyline (0.5, 1) (1.2, 1) (1.2, -1) (0.5, -1), passes round x = 1 with
    /// a leg over the patch and one under it. A region pick keeps what it picks, 1, or that sheet
    /// whole, 0.4 × 3.4 = 1.36; a side pick is refused at one place, in either order of its faces.
    #[test]
    fn a_sheet_the_tools_end_keeps_from_a_cut_has_no_side() {
        let xz = |y: f64| Plane::new(Vec3::new(0.0, y, 0.0), Vec3::X, Vec3::Z).unwrap();
        let chain = |at: &[(f64, f64)]| -> Vec<Seg2> {
            at.windows(2).map(|p| Seg2::Line { a: Vec2::new(p[0].0, p[0].1), b: Vec2::new(p[1].0, p[1].1) }).collect()
        };
        let tool = bilinear([[0.0, -2.0, 0.0], [1.0, -2.0, 0.0], [0.0, 2.0, 0.0], [1.0, 2.0, 0.0]]);
        let round = [(0.5, 1.0), (1.2, 1.0), (1.2, -1.0), (0.5, -1.0)];
        let mut back = round;
        back.reverse();
        let mut said = Vec::new();
        for at in [round, back] {
            let strip = extrude_sheet(&xz(0.0), &[chain(&[(0.5, -1.0), (0.5, 1.0)])], -0.5, 0.5).unwrap();
            let beside = extrude_sheet(&xz(0.8), &[chain(&at)], -0.2, 0.2).unwrap();
            let x = stitch(&[&strip, &beside], 1e-6).unwrap();
            assert_eq!(x.face_count(), 4);
            assert!(rel(area(&x), 3.36) < 1e-12, "{}", area(&x));
            let mut wrong = Vec::new();
            let (above, over) = ([Vec3::new(0.5, 0.0, 0.5)], [Vec3::new(0.7, 0.8, 1.0)]);
            check_picks(&x, &tool, &[(TrimKeep::Regions(&above), 1.0), (TrimKeep::Regions(&over), 1.36)], &mut wrong);
            assert!(wrong.is_empty(), "{wrong:#?}");
            for p in [above[0], over[0], Vec3::new(0.5, 0.0, -0.5)] {
                match meet(&x, &tool, true, TrimKeep::Side(p), "first") {
                    Err(e) => {
                        let at = e.location().and_then(|l| l.point).unwrap();
                        assert!((0.6..1.0).contains(&at[1]), "{at:?}");
                        said.push(e.to_string());
                    }
                    Ok(Meet::Cut(kept)) => panic!("{p:?}: {} kept", area(&kept)),
                    Ok(_) => panic!("{p:?}: not cut"),
                }
            }
        }
        assert!(said.iter().all(|e| *e == said[0] && e.contains("can't be told: the other surface ends") && e.contains("at (")), "{said:#?}");
    }

    /// Nor has a separate sheet that no cut comes to and that lies within the zone of the tool: the
    /// strip of [`a_sheet_the_tools_end_keeps_from_a_cut_has_no_side`], and beside it the rectangle x
    /// 0.3…0.7, y 0.6…1 over the patch's interior, half a zone above it, half a zone below, and on it.
    /// A region pick keeps half the strip, 1, or the rectangle, 0.16; a side pick is refused at the
    /// rectangle, wherever its point is, in either order of the faces.
    #[test]
    fn a_separate_sheet_within_the_zone_has_no_side() {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let tool = bilinear([[0.0, -2.0, 0.0], [1.0, -2.0, 0.0], [0.0, 2.0, 0.0], [1.0, 2.0, 0.0]]);
        let strip = || extrude_sheet(&xz, &[vec![Seg2::Line { a: Vec2::new(0.5, -1.0), b: Vec2::new(0.5, 1.0) }]], -0.5, 0.5).unwrap();
        let mut wrong = Vec::new();
        for z in [0.5 * ZONE, -0.5 * ZONE, 0.0] {
            let flat = rect(&Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY }, 0.3, 0.6, 0.7, 1.0);
            for first in [true, false] {
                let strip = strip();
                let x = stitch(&if first { [&strip, &flat] } else { [&flat, &strip] }, 1e-6).unwrap();
                assert_eq!(x.face_count(), 2);
                let (above, over) = ([Vec3::new(0.5, 0.0, 0.5)], [Vec3::new(0.5, 0.8, z)]);
                check_picks(&x, &tool, &[(TrimKeep::Regions(&above), 1.0), (TrimKeep::Regions(&over), 0.16)], &mut wrong);
                for p in [above[0], over[0], Vec3::new(0.5, 0.0, -0.5)] {
                    match meet(&x, &tool, true, TrimKeep::Side(p), "first") {
                        Err(e) => {
                            let at = e.location().and_then(|l| l.point);
                            if !at.is_some_and(|at| (0.6..1.0).contains(&at[1])) || !e.to_string().contains("does not cut that part") {
                                wrong.push(format!("z = {z}, {first}, {p:?}: {e} ({at:?})"));
                            }
                        }
                        Ok(Meet::Cut(kept)) => wrong.push(format!("z = {z}, {first}, {p:?}: {} kept", area(&kept))),
                        Ok(_) => wrong.push(format!("z = {z}, {first}, {p:?}: not cut")),
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A point whose side the tool does not give is refused with its place, not taken as behind it.
    /// The nearest point of the cone to one on its axis past its apex is the apex, which has no
    /// normal.
    #[test]
    fn a_side_that_cant_be_read_is_refused_at_the_pick() {
        let line = Seg2::Line { a: Vec2::new(1.0, 0.0), b: Vec2::new(3.0, 2.0) };
        let cone =
            crate::revolve_sheet(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), &[vec![line]], Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, 2.0 * PI)
                .unwrap();
        let sheet = rect(&Plane { origin: Vec3::new(0.0, 0.0, 1.0), ..Plane::XY }, -5.0, -5.0, 5.0, 5.0);
        // The cone, r = z + 1, cuts z = 1 along the circle of radius 2.
        let e = match meet(&sheet, &cone, true, TrimKeep::Side(Vec3::new(0.0, 0.0, -4.0)), "first") {
            Err(e) => e.to_string(),
            Ok(Meet::Cut(kept)) => panic!("{} kept", area(&kept)),
            Ok(_) => panic!("not cut"),
        };
        assert!(e.contains("(0, 0, -4) is on can't be told"), "{e}");
    }

    /// The side a face leaves a cut on is read along the face itself. The sheet on the x, z polyline
    /// (0, -1) (0, 2e-5) (3, 2e-5), y -1…1, turns 2e-5 above the patch z = 0, x -1…1, and runs on over
    /// it and past its end: below the cut 2, above it 2 × (3 + 2e-5). A flat contact: the sheet z =
    /// 5 (x / 50)⁵ is within the zone of z = 0 for |x| < 3.6, so the flat sheet x -40…40, y -30…30
    /// is cut somewhere there, or refused with the place, never kept whole or by the wrong half.
    #[test]
    fn a_side_is_read_along_the_face() {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let tool = bilinear([[-1.0, -2.0, 0.0], [1.0, -2.0, 0.0], [-1.0, 2.0, 0.0], [1.0, 2.0, 0.0]]);
        let low = 2e-5;
        let x = extrude_sheet(&xz, &[vec![line((0.0, -1.0), (0.0, low)), line((0.0, low), (3.0, low))]], -1.0, 1.0).unwrap();
        let mut wrong = Vec::new();
        let (below, above) = (Vec3::new(0.0, 0.0, -0.5), Vec3::new(0.5, 0.0, low));
        let rest = 2.0 * (3.0 + low);
        check_picks(
            &x,
            &tool,
            &[(TrimKeep::Regions(&[below]), 2.0), (TrimKeep::Regions(&[above]), rest), (TrimKeep::Side(below), 2.0), (TrimKeep::Side(above), rest)],
            &mut wrong,
        );
        assert!(wrong.is_empty(), "{wrong:#?}");
        // z = 5 u⁵, u = x / 50: the points of its degree-5 net have z 5 (-1)^(5 - i).
        let points: Vec<Vec3> = [-1.0, 1.0]
            .iter()
            .flat_map(|y| (0..6).map(move |i| Vec3::new(-50.0 + 20.0 * f64::from(i), 40.0 * y, if i % 2 == 0 { -5.0 } else { 5.0 })))
            .collect();
        let knots = [[[0.0; 6], [1.0; 6]].concat(), vec![0.0, 0.0, 1.0, 1.0]];
        let flat = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([5, 1], knots, &points, &[1.0; 12]).unwrap()).unwrap();
        let sheet = rect(&Plane::XY, -40.0, -30.0, 40.0, 30.0);
        for side in [1.0, -1.0] {
            for keep in [TrimKeep::Side(Vec3::new(30.0 * side, 0.0, 0.0)), TrimKeep::Regions(&[Vec3::new(30.0 * side, 0.0, 0.0)])] {
                match meet(&sheet, &flat, true, keep, "first") {
                    Ok(Meet::Cut(kept)) => {
                        let b = measure(&kept).unwrap().bbox;
                        assert!((area(&kept) - 2400.0).abs() < 60.0 * 4.0 && b.max.x.max(-b.min.x) > 39.0, "{keep:?}: {}", area(&kept));
                        assert!(if side > 0.0 { b.min.x > -4.0 } else { b.max.x < 4.0 }, "{keep:?}: {b:?}");
                    }
                    Ok(_) => panic!("{keep:?}: not cut"),
                    Err(e) => assert!(e.to_string().contains("can't be told") && e.to_string().contains("at ("), "{keep:?}: {e}"),
                }
            }
        }
    }

    /// A join that can't be proved on the tool or off it parts nothing for certain, and pieces that
    /// hang together only by such a join have a side only where both have it.
    #[test]
    fn a_join_that_may_be_off_the_tool_tells_no_side() {
        use PieceSide::{Ahead, Apart, Behind, Both, Unsure};
        assert_eq!(open_join(Some(true), Some(false)), Join::Unsure);
        assert_eq!(open_join(Some(true), Some(true)), Join::Joins);
        assert_eq!(open_join(None, Some(true)), Join::Unsure);
        assert_eq!(open_join(None, None), Join::Unsure);
        assert_eq!(one_side(&[Ahead, Ahead]), Ahead);
        assert_eq!(one_side(&[Ahead, Behind, Ahead]), Both);
        assert_eq!(one_side(&[Ahead, Unsure, Behind]), Unsure);
        assert_eq!(agreed(&[Ahead, Behind, Ahead, Apart], &[0, 0, 1, 2]), vec![Unsure, Unsure, Ahead, Apart]);
        assert_eq!(agreed(&[Ahead, Ahead, Apart, Behind], &[0, 0, 0, 1]), vec![Unsure, Unsure, Unsure, Behind]);
    }

    /// What a pick makes of a join that can't be told: the strip x 0…4, y 0…1, in four pieces of 1, by
    /// a plane at x = 2 that surely parts it, and the join at x = 1 given as not told. A pick past the
    /// cut keeps its 2 whatever that join does. One before it, on one side of that join, hangs on it,
    /// and is refused with the place. One on each side keeps both either way. A point right on the
    /// join picks neither side of what may be a cut, though both beside it are picked.
    #[test]
    fn a_pick_that_hangs_on_a_join_that_cant_be_told_is_refused_there() {
        let at = |x: f64| SplitTool::Plane(Plane::new(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let mut x = rect(&Plane::XY, 0.0, 0.0, 4.0, 1.0);
        for cut in [1.0, 2.0, 3.0] {
            let all: Vec<usize> = (0..x.face_count()).collect();
            x = crate::splitface::split_if_crossed(&x, &all, &at(cut)).unwrap().unwrap().0;
        }
        assert_eq!(x.face_count(), 4);
        let brep = x.scx().unwrap();
        let ids = x.ids().unwrap();
        let mut joins = BTreeMap::new();
        for e in brep.edges() {
            for pair in crate::splitface::face_pairs(ids, e) {
                let at = edge_middle(e).unwrap().x;
                joins.insert(
                    (e.id(), pair),
                    if at < 1.5 {
                        Join::Unsure
                    } else if at < 2.5 {
                        Join::Parts
                    } else {
                        Join::Joins
                    },
                );
            }
        }
        assert_eq!(joins.len(), 3);
        let inner = crate::splitface::inner_points(&x).unwrap();
        let sides = inner.iter().map(|p| if p.unwrap().x < 2.0 { PieceSide::Unsure } else { PieceSide::Ahead }).collect();
        let cut = Parted { split: whole(&x), sides, joins, why: "a test says so" };
        assert!(cut.parts().unwrap());
        let p = |x: f64| Vec3::new(x, 0.5, 0.0);
        let pick = |at: &[Vec3]| keep_cut(&x, &cut, &SplitTool::Plane(Plane::XY), TrimKeep::Regions(at));
        for (at, want) in [(vec![p(3.5)], 2.0), (vec![p(3.0)], 2.0), (vec![p(0.5), p(1.5)], 2.0), (vec![p(0.5), p(1.5), p(3.5)], 4.0)] {
            let kept = pick(&at).unwrap();
            assert!(rel(area(&kept), want) < 1e-12, "{at:?}: {}", area(&kept));
        }
        for at in [vec![p(0.5)], vec![p(1.5)], vec![p(0.5), p(3.5)]] {
            let e = pick(&at).unwrap_err().to_string();
            assert!(e.contains("can't be told: a test says so") && e.contains("the piece at ("), "{at:?}: {e}");
        }
        for at in [vec![p(1.0)], vec![p(0.5), p(1.5), p(1.0)]] {
            let e = pick(&at).unwrap_err().to_string();
            assert!(e.contains("lies on a cut"), "{at:?}: {e}");
        }
        let e = keep_cut(&x, &cut, &SplitTool::Plane(Plane::XY), TrimKeep::Side(p(3.5))).unwrap_err().to_string();
        assert!(e.contains("can't be told: a test says so"), "{e}");
    }

    /// A surface the cut is not finished on is refused with a point of the part still to cut: two
    /// strips across x = 0, of which only one is cut there.
    #[test]
    fn a_cut_still_to_make_is_refused_with_its_place() {
        let tool = SplitTool::Plane(Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap());
        let (near, far) = (rect(&Plane::XY, -1.0, 0.0, 1.0, 1.0), rect(&Plane::XY, -1.0, 5.0, 1.0, 6.0));
        let two = stitch(&[&near, &far], 1e-6).unwrap();
        let part = crate::split_faces(&two, &[0], &tool).unwrap();
        assert_eq!(part.face_count(), 3);
        let e = crate::splitface::cut_is_whole(&part, &tool).unwrap_err();
        let at = e.location().and_then(|l| l.point).unwrap();
        assert!((5.0..6.0).contains(&at[1]), "{at:?}");
        assert!(e.to_string().contains("still crosses the part at ("), "{e}");
        let both = crate::split_faces(&two, &[0, 1], &tool).unwrap();
        crate::splitface::cut_is_whole(&both, &tool).unwrap();
    }

    /// One face folded back round the tool's end: the arc of radius 0.3 about (1, 0) in x, z, from 10°
    /// under its left end, over the top and down to 10° past its foot, 280° in all, y -1…1. The patch
    /// z = 0, x -1…1, cuts it once, at x = 0.7: 10° below it and 270° that leave it upwards and come back under it.
    /// The end there, under the patch, has the offset of the other side, and a side pick at it is
    /// refused with the place.
    #[test]
    fn a_face_folded_back_under_the_tool_keeps_the_side_it_leaves_on() {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let tool = bilinear([[-1.0, -2.0, 0.0], [1.0, -2.0, 0.0], [-1.0, 2.0, 0.0], [1.0, 2.0, 0.0]]);
        let degree = PI / 180.0;
        let arc = Seg2::Arc { center: Vec2::new(1.0, 0.0), radius: 0.3, start: 190.0 * degree, sweep: -280.0 * degree };
        let x = extrude_sheet(&xz, &[vec![arc]], -1.0, 1.0).unwrap();
        assert_eq!(x.face_count(), 1);
        let on = |angle: f64| Vec3::new(1.0 + 0.3 * (angle * degree).det_cos(), 0.0, 0.3 * (angle * degree).det_sin());
        let (short, long) = (0.6 * 10.0 * degree, 0.6 * 270.0 * degree);
        let mut wrong = Vec::new();
        check_picks(
            &x,
            &tool,
            &[
                (TrimKeep::Regions(&[on(185.0)]), short),
                (TrimKeep::Regions(&[on(90.0)]), long),
                (TrimKeep::Regions(&[on(-85.0)]), long),
                (TrimKeep::Side(on(185.0)), short),
                (TrimKeep::Side(on(120.0)), long),
            ],
            &mut wrong,
        );
        assert!(wrong.is_empty(), "{wrong:#?}");
        match meet(&x, &tool, true, TrimKeep::Side(on(-89.5)), "first") {
            Err(e) => assert!(e.to_string().contains("can't be told: the surface passes round"), "{e}"),
            Ok(_) => panic!("not refused"),
        }
    }

    /// An ordinary cut by a tool that ends is never refused: a patch far wider than the surface,
    /// flat, tilted or twisted (z = ±xy / 20 + 0.3 for the last), right across a sheet, walls of four
    /// faces, a tube, a cone, a ball and a spline tube, whose seams lie anywhere on the cut. Each
    /// side pick and each region pick keeps its part, and the two parts are the whole.
    #[test]
    fn an_ordinary_cut_by_a_patch_is_never_refused() {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let turned = |seg: Seg2| crate::revolve_sheet(&xz, &[vec![seg]], Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, 2.0 * PI).unwrap();
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let square = Loop2::polygon(&[v(-3.0, -3.0), v(3.0, -3.0), v(3.0, 3.0), v(-3.0, 3.0)]).segs;
        let below = Plane { origin: Vec3::new(0.0, 0.0, -5.0), ..Plane::XY };
        let circle = Seg2::Arc { center: Vec2::ZERO, radius: 3.0, start: 0.0, sweep: 2.0 * PI };
        let quarter = |a: Vec2, b: Vec2| Seg2::Cubic { p0: a, p1: a + b * 0.6, p2: b + a * 0.6, p3: b };
        let round = [v(3.0, 0.0), v(0.0, 2.0), v(-3.0, 0.0), v(0.0, -2.0), v(3.0, 0.0)];
        let oval = round.windows(2).map(|p| quarter(p[0], p[1])).collect();
        let targets = [
            ("sheet", rect(&xz, -3.0, -5.0, 3.0, 5.0)),
            ("walls", extrude_sheet(&below, &[square], 0.0, 10.0).unwrap()),
            ("tube", extrude_sheet(&below, &[vec![circle]], 0.0, 10.0).unwrap()),
            ("spline tube", extrude_sheet(&below, &[oval], 0.0, 10.0).unwrap()),
            ("cone", turned(line((1.0, -5.0), (4.0, 5.0)))),
            ("ball", turned(Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: -1.4, sweep: 2.8 })),
        ];
        let patch = |z: [f64; 4]| bilinear([[-20.0, -20.0, z[0]], [20.0, -20.0, z[1]], [-20.0, 20.0, z[2]], [20.0, 20.0, z[3]]]);
        let tools = [
            ("flat", patch([0.0; 4])),
            ("raised", patch([0.3; 4])),
            ("tilted", patch([-8.0, 8.0, -8.0, 8.0])),
            ("twisted", patch([20.3, -19.7, -19.7, 20.3])),
        ];
        let mut wrong = Vec::new();
        for (what, x) in &targets {
            // A point of the surface near each end.
            let ends = [1.0, -1.0].map(|s| {
                crate::distance::point_closest(
                    Vec3::new(3.0, 0.0, 4.5 * s),
                    x,
                    crate::distance::Members::Faces(&(0..x.face_count()).collect::<Vec<_>>()),
                )
                .unwrap()
                .unwrap()
                .to
            });
            for (how, tool) in &tools {
                let mut parts = [[0.0; 2]; 2];
                for (k, p) in ends.iter().enumerate() {
                    for (n, keep) in [TrimKeep::Side(*p), TrimKeep::Regions(&[*p])].into_iter().enumerate() {
                        match meet(x, tool, true, keep, "first") {
                            Ok(Meet::Cut(kept)) => parts[n][k] = area(&kept),
                            Ok(_) => wrong.push(format!("{what}, {how}, {keep:?}: not cut")),
                            Err(e) => wrong.push(format!("{what}, {how}, {keep:?}: {e}")),
                        }
                    }
                }
                for [a, b] in parts {
                    if a <= 0.0 || b <= 0.0 || rel(a + b, area(x)) > 1e-6 {
                        wrong.push(format!("{what}, {how}: {a} and {b} of {}", area(x)));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// [`mutual_trim_telling`]'s first surface, trimmed at `rigor`, and what it tells.
    fn trimmed(rigor: crate::rigor::Rigor, x: &Body, tool: &Body, keep: TrimKeep) -> Result<(Body, Vec<UnprovedSide>)> {
        crate::with_rigor(rigor, || {
            let mut unproved = Vec::new();
            match super::meet(x, tool, true, keep, "first", &mut unproved)? {
                Meet::Cut(kept) => Ok((*kept, unproved)),
                _ => Err(KernelError::Failed("not cut".into())),
            }
        })
    }

    /// A side that is read at places along a cut and not proved between them. The patch z = x / 2000
    /// (1 + y / 40), x and y -20…20, cuts the sheet z = 0, x and y -3…3, along x = 0 at under a
    /// thousandth of a radian: halves of 18. A fast trim keeps the half picked, by a side or a region,
    /// and tells the cut; a certified one refuses, and one told nowhere is refused with the place.
    /// The wall x = 10, y -1…1, z -3…3, in the same body, is cut square along z = (1 + y / 40) / 200: a
    /// region pick on it, 6 - 1/100, hangs on no other cut and tells nothing.
    #[test]
    fn a_side_that_is_not_proved_is_told_or_refused() {
        use crate::rigor::Rigor::{Certified, Fast};
        let slight = bilinear([[-20.0, -20.0, -0.005], [20.0, -20.0, 0.005], [-20.0, 20.0, -0.015], [20.0, 20.0, 0.015]]);
        let flat = rect(&Plane::XY, -3.0, -3.0, 3.0, 3.0);
        let both = stitch(&[&flat, &wall_at(10.0, -1.0, 1.0, -3.0, 3.0)], 1e-6).unwrap();
        let (at, top) = (Vec3::new(1.0, 1.0, 0.0), Vec3::new(10.0, 0.0, 2.0));
        let on_the_cut = |u: &UnprovedSide| {
            let [x, y, z] = u.at.at.point.unwrap();
            u.of_first && x.abs() < 0.03 && y.abs() < 3.0 && z.abs() < 1e-5 && u.over[0] < u.over[1] && !u.at.located().edge.unwrap().is_shapeless()
        };
        for keep in [TrimKeep::Side(at), TrimKeep::Regions(&[at])] {
            let (kept, told) = trimmed(Fast, &flat, &slight, keep).unwrap();
            assert!(rel(area(&kept), 18.0) < 1e-2, "{keep:?}: {}", area(&kept));
            assert!(told.len() == 1 && told.iter().all(on_the_cut), "{keep:?}: {told:?}");
            let e = trimmed(Certified, &flat, &slight, keep).unwrap_err();
            assert!(e.to_string().contains("could not be proved between them") && e.location().is_some(), "{keep:?}: {e}");
        }
        for rigor in [Fast, Certified] {
            let (kept, told) = trimmed(rigor, &both, &slight, TrimKeep::Regions(&[top])).unwrap();
            assert!(rel(area(&kept), 5.99) < 1e-6, "{}", area(&kept));
            assert!(told.is_empty(), "{told:?}");
        }
        let _ = (crate::take_feature_notes(), crate::take_warning_places());
        let picks = (TrimKeep::Side(at), TrimKeep::Side(Vec3::new(10.0, 10.0, 0.00625)));
        crate::with_rigor(Fast, || {
            let (_, _, told) = trim_telling(&flat, &slight, picks.0, picks.1).unwrap();
            assert!(told.iter().any(on_the_cut));
            let e = mutual_trim(&flat, &slight, picks.0, picks.1, false).unwrap_err();
            assert!(e.to_string().contains("not proved") && e.location().is_some(), "{e}");
        });
        assert!(crate::take_feature_notes().is_empty() && crate::take_warning_places().is_empty());
    }

    /// A patch over x from `x0` to `x1` and y from -1 to 1, laid out in space by `lay`, but for its
    /// upper border, which dips to `least` at x = 0.4 and is back at 1 by 0.32 and 0.48.
    fn dipping(x0: f64, x1: f64, least: f64, lay: impl Fn(f64, f64) -> [f64; 3]) -> Body {
        let u = vec![x0, x0, x0, 0.32, 0.36, 0.40, 0.44, 0.48, x1, x1, x1];
        // The border's x is the parameter, and two equal heights in a row are met between them.
        let top = [1.0, 1.0, 1.0, least, least, 1.0, 1.0, 1.0];
        let across: Vec<f64> = u.windows(3).skip(1).take(top.len()).map(|w| 0.5 * (w[0] + w[1])).collect();
        let row = |ys: [f64; 8]| across.iter().zip(ys).map(|(x, y)| lay(*x, y)).collect::<Vec<_>>();
        let points: Vec<Vec3> = [row([-1.0; 8]), row(top)].concat().iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        let knots = [u, vec![0.0, 0.0, 1.0, 1.0]];
        crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([2, 1], knots, &points, &[1.0; 16]).unwrap()).unwrap()
    }

    /// Two flat surfaces at 45 degrees, cut along x, one of them reaching only a few millionths of a
    /// millimetre past the cut near x = 0.4 and far past it wherever the sides are read. The angle
    /// is proved all along, but nothing shows the side there: Fast keeps what the reads say and tells
    /// the stretch, Certified refuses the pick with its place, before anything is joined or picked.
    ///
    /// `lobes`: the areas in y and x of what the sheet has above the cut on either side of x = 0.4.
    /// `lost`: its border lies within the zone of the cut there, so the split parts the two, and a
    /// region pick keeps only those it is on, which the warning says. A side pick keeps both.
    fn check_thin(which: &str, sheet: &Body, tool: &Body, lobes: [f64; 2], lost: bool) {
        use crate::rigor::Rigor::{Certified, Fast};
        let at = |x: f64, y: f64| Vec3::new(x, y, y);
        let (left, right, below) = (at(0.2, 0.5), at(0.7, 0.5), at(0.7, -0.5));
        let both = lobes[0] + lobes[1];
        let one = |k: usize| if lost { lobes[k] } else { both };
        for (keep, expected, parted) in [
            (TrimKeep::Side(left), both, false),
            (TrimKeep::Side(right), both, false),
            (TrimKeep::Side(below), 1.0, false),
            (TrimKeep::Regions(&[left]), one(0), lost),
            (TrimKeep::Regions(&[right]), one(1), lost),
            (TrimKeep::Regions(&[left, right]), both, false),
            (TrimKeep::Regions(&[below]), 1.0, false),
        ] {
            let (kept, told) = trimmed(Fast, sheet, tool, keep).unwrap();
            assert!(rel(area(&kept), expected * 2.0_f64.sqrt()) < 1e-5, "{which}, {keep:?}: {} for {}", area(&kept), expected * 2.0_f64.sqrt());
            let places: Vec<_> = told.iter().map(|u| (u.at.at.point.unwrap(), u.over)).collect();
            assert!(!told.is_empty(), "{which}, {keep:?}");
            for (u, ([x, y, z], [from, to])) in told.iter().zip(&places) {
                assert!(
                    (x - 0.4).abs() < 0.05 && y.abs() < 1e-5 && z.abs() < 1e-5 && 0.0 < to - from && to - from < 0.1,
                    "{which}, {keep:?}: {places:?}"
                );
                assert!(u.of_first && !u.at.located().edge.unwrap().is_shapeless(), "{which}, {keep:?}: {places:?}");
            }
            assert_eq!(told.iter().any(|u| u.neck_lost.is_some()), parted, "{which}, {keep:?}");
            // The warning says what the neck cost, where it did.
            note_unproved_sides("Sheet", "Sheet", &told);
            let _ = crate::take_warning_places();
            let words: Vec<_> = crate::take_feature_notes().iter().map(crate::FeatureNote::words).collect();
            let said = "The cut goes through a neck of Sheet near";
            assert!(
                words.len() == 1 && words[0].contains(said) == parted && words[0].contains("the part beyond it was not kept") == parted,
                "{words:?}"
            );
            assert!(told.iter().filter_map(|u| u.neck_lost).all(|p| (p - at(0.4, 0.0)).len() < 1e-4), "{which}, {keep:?}");
            let e = trimmed(Certified, sheet, tool, keep).unwrap_err();
            assert!(e.to_string().contains("could not be proved between them") && e.location().is_some(), "{which}, {keep:?}: {e}");
        }
    }

    fn aslant(x: f64, y: f64) -> [f64; 3] {
        [x, y, y]
    }

    fn level(x: f64, y: f64) -> [f64; 3] {
        [x, y, 0.0]
    }

    fn plain(x0: f64, x1: f64, r: f64, lay: impl Fn(f64, f64) -> [f64; 3]) -> Body {
        bilinear([lay(x0, -r), lay(x1, -r), lay(x0, r), lay(x1, r)])
    }

    #[test]
    fn a_side_over_too_thin_a_tool_is_told_or_refused() {
        for thin in [5e-6, 9e-6] {
            check_thin("the tool", &plain(0.0, 1.0, 1.0, aslant), &dipping(-0.5, 1.5, thin, level), [0.4, 0.6], false);
        }
    }

    #[test]
    fn a_side_of_too_thin_a_strip_is_told_or_refused() {
        let tool = plain(-0.5, 1.5, 2.0, level);
        check_thin("the patch", &dipping(0.0, 1.0, 5e-6, aslant), &tool, [0.36, 0.56], true);
        // The same dip as a trim of a flat face.
        let up = 0.5_f64.sqrt();
        let slope = Plane::new(Vec3::ZERO, Vec3::X, Vec3::new(0.0, up, up)).unwrap();
        let v = |x: f64, y: f64| Vec2::new(x, y * 2.0_f64.sqrt());
        for (thin, lost) in [(5e-6, true), (9e-6, true), (1.2e-5, false)] {
            let dip = |a: f64, b: f64, from: f64, to: f64| Seg2::Cubic {
                p0: v(a, from),
                p1: v(0.5 * (a + b), from),
                p2: v(0.5 * (a + b), to),
                p3: v(b, to),
            };
            let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
            let segs = vec![
                line(v(0.0, -1.0), v(1.0, -1.0)),
                line(v(1.0, -1.0), v(1.0, 1.0)),
                line(v(1.0, 1.0), v(0.48, 1.0)),
                dip(0.48, 0.4, 1.0, thin),
                dip(0.4, 0.32, thin, 1.0),
                line(v(0.32, 1.0), v(0.0, 1.0)),
                line(v(0.0, 1.0), v(0.0, -1.0)),
            ];
            let sheet = patch_region(&slope, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap();
            check_thin("the flat face", &sheet, &tool, [0.36, 0.56], lost);
        }
    }

    /// At its end the cut comes to a corner of the tool or the sheet of `rise` in 1: beside the end
    /// there is next to nothing of one of them past the cut. A corner of 7 degrees is not proved
    /// there and is told or refused, at the end; one of 45 is ordinary, and nothing is told.
    #[test]
    fn a_side_in_a_narrow_corner_is_told_or_refused() {
        use crate::rigor::Rigor::{Certified, Fast};
        let corner = |x0: f64, x1: f64, rise: f64, off: f64, lay: fn(f64, f64) -> [f64; 3]| {
            bilinear([lay(x0, -1.0), lay(x1, -1.0), lay(x0, rise * x0 + off), lay(x1, rise * x1 + off)])
        };
        let tool = plain(-0.5, 1.5, 2.0, level);
        for (how, sheet, tool, told_at_end) in [
            ("the tool's", plain(0.0, 1.0, 1.0, aslant), corner(-0.5, 1.5, 0.125, 0.0, level), true),
            // The sheet lies aslant: its corner is √2 times as wide in its own plane.
            ("the sheet's", corner(0.0, 1.0, 0.08, 0.0, aslant), tool.clone(), true),
            // The tool's end misses the cut's by half a millionth of a millimetre: not the same point.
            ("the tool's, beside the end", plain(0.0, 1.0, 1.0, aslant), corner(-0.5, 1.5, 1.0, -5e-7, level), true),
            ("the tool's, wide", plain(0.0, 1.0, 1.0, aslant), corner(-0.5, 1.5, 1.0, 0.0, level), false),
            ("the sheet's, wide", corner(0.0, 1.0, 1.0, 0.0, aslant), tool, false),
        ] {
            for y in [0.05, -0.5] {
                let at = Vec3::new(0.95, y, y);
                for keep in [TrimKeep::Side(at), TrimKeep::Regions(&[at])] {
                    let (_, told) = trimmed(Fast, &sheet, &tool, keep).unwrap();
                    let xs: Vec<_> = told.iter().map(|u| u.at.at.point.unwrap()[0]).collect();
                    assert_eq!(!xs.is_empty(), told_at_end, "{how}, {keep:?}: {xs:?}");
                    assert!(xs.iter().all(|x| *x < 0.05) && told.iter().all(|u| u.neck_lost.is_none()), "{how}, {keep:?}: {xs:?}");
                    match trimmed(Certified, &sheet, &tool, keep) {
                        Ok(_) => assert!(!told_at_end, "{how}, {keep:?}"),
                        Err(e) => {
                            assert!(told_at_end && e.to_string().contains("could not be proved between them"), "{how}, {keep:?}: {e}");
                            assert!(e.location().is_some(), "{how}, {keep:?}");
                        }
                    }
                }
            }
        }
    }

    /// A tool that covers the plane beside the cut twice: a shallow helicoid, r 1…3, half a millimetre
    /// a turn, 1.5 turns about z. The sheet y = 0, x 1.5…2.5, z -0.2…0.7 is cut by one coil at
    /// z = 0 and by the next at z = 0.5. Each cut is proved on its own coil: nothing is told, and the
    /// part between, 1 by 0.5, over the one and under the other, is kept by a region pick and is on
    /// no one side.
    #[test]
    fn each_coil_of_a_helicoid_cuts_on_its_own() {
        // Quadratic, its points half a step off, so that it goes through the angles of whole steps.
        let turn = |k: usize| std::f64::consts::TAU * (k as f64 - 8.5) / 32.0;
        let row = |r: f64| (0..=49).map(move |k| Vec3::new(r * turn(k).det_cos(), r * turn(k).det_sin(), 0.5 * turn(k) / std::f64::consts::TAU));
        let points: Vec<Vec3> = row(1.0).chain(row(3.0)).collect();
        let mut u = vec![0.0; 3];
        u.extend((1..48).map(f64::from));
        u.extend([48.0; 3]);
        let net = solidcraft_geom::bspline::NurbsSurface::new([2, 1], [u, vec![0.0, 0.0, 1.0, 1.0]], &points, &[1.0; 100]).unwrap();
        let tool = crate::nurbs_sheet(&net).unwrap();
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let sheet = rect(&xz, 1.5, -0.2, 2.5, 0.7);
        for rigor in [crate::rigor::Rigor::Fast, crate::rigor::Rigor::Certified] {
            for (z, expected) in [(-0.1, 0.2), (0.25, 0.5), (0.6, 0.2)] {
                let (kept, told) = trimmed(rigor, &sheet, &tool, TrimKeep::Regions(&[Vec3::new(2.0, 0.0, z)])).unwrap();
                assert!(told.is_empty(), "{z}: {told:?}");
                assert!(rel(area(&kept), expected) < 1e-9, "{z}: {}", area(&kept));
            }
            assert!(trimmed(rigor, &sheet, &tool, TrimKeep::Side(Vec3::new(2.0, 0.0, 0.25))).is_err());
        }
    }

    /// The same shapes where the border dips but keeps a hundredth of a millimetre: enough room.
    #[test]
    fn a_dip_that_leaves_room_tells_nothing() {
        for (sheet, tool) in
            [(plain(0.0, 1.0, 1.0, aslant), dipping(-0.5, 1.5, 0.01, level)), (dipping(0.0, 1.0, 0.01, aslant), plain(-0.5, 1.5, 2.0, level))]
        {
            for y in [0.5, -0.5] {
                let at = Vec3::new(0.7, y, y);
                for rigor in [crate::rigor::Rigor::Fast, crate::rigor::Rigor::Certified] {
                    let (_, told) = trimmed(rigor, &sheet, &tool, TrimKeep::Side(at)).unwrap();
                    assert!(told.is_empty(), "{told:?}");
                }
            }
        }
    }

    /// An ordinary trim tells nothing, however it is asked: a plane's cut, a cylinder's and a
    /// patch's, flat, bent or a few degrees off the sheet's own plane.
    #[test]
    fn an_ordinary_trim_tells_nothing() {
        let sheet = rect(&Plane::XY, -3.0, -3.0, 3.0, 3.0);
        let circle = Seg2::Arc { center: Vec2::ZERO, radius: 2.0, start: 0.0, sweep: 2.0 * PI };
        let below = Plane { origin: Vec3::new(0.0, 0.0, -5.0), ..Plane::XY };
        let tools = [
            ("plane", wall_at(1.0, -5.0, 5.0, -5.0, 5.0)),
            ("cylinder", extrude_sheet(&below, &[vec![circle]], 0.0, 10.0).unwrap()),
            ("flat patch", bilinear([[1.0, -9.0, -9.0], [1.0, 9.0, -9.0], [1.0, -9.0, 9.0], [1.0, 9.0, 9.0]])),
            ("bent patch", bilinear([[1.0, -9.0, -9.0], [2.0, 9.0, -9.0], [2.0, -9.0, 9.0], [1.0, 9.0, 9.0]])),
            ("shallow patch", bilinear([[-9.0, -9.0, -0.5], [9.0, -9.0, 0.5], [-9.0, 9.0, -0.5], [9.0, 9.0, 0.5]])),
        ];
        for (how, tool) in &tools {
            for p in [Vec3::new(2.9, 2.9, 0.0), Vec3::new(-0.5, 0.0, 0.0)] {
                for keep in [TrimKeep::Side(p), TrimKeep::Regions(&[p])] {
                    let (fast, told) = trimmed(crate::rigor::Rigor::Fast, &sheet, tool, keep).unwrap();
                    assert!(told.is_empty(), "{how}, {keep:?}: {told:?}");
                    let (certified, _) = trimmed(crate::rigor::Rigor::Certified, &sheet, tool, keep).unwrap();
                    assert!(rel(area(&fast), area(&certified)) < 1e-9, "{how}, {keep:?}");
                }
            }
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
        let cut =
            cut_by(&floor, &SplitTool::Face { body: &grown.body, face: 0 }, TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)), true, "first", &mut Vec::new())
                .unwrap();
        assert_eq!(unmet_cuts(&grown.body, &floor, &cut).unwrap().0.len(), 1, "the floor's cut under the −x end is unmet");
        let below = SplitTool::Plane(Plane::new(Vec3::new(0.0, 0.0, -4.5), Vec3::X, Vec3::Y).unwrap());
        let target = Target { one: true, tool: &below, sheet: &floor };
        let (ta, tf, note) = every_short_side(&a, &grown, &target, &floor, cut.clone(), None, ShortSides::Every, "second", &mut Vec::new()).unwrap();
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
        assert_eq!(rim.edges.len(), 4);
        for ((mid, _), edge) in rim.edges.iter().zip(&rim.edge_ids) {
            let end = mid.x.abs() > 4.9;
            assert_eq!(heads_toward(&a, *edge, *mid, &gap).unwrap(), end, "the edge at {mid}");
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
}
