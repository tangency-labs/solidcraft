//! Trim: a surface body cut where a tool meets it (a plane, another body's face or complete
//! bounded sheet, or sketch curves swept onto it or dropped square onto it), keeping the side
//! of a point or the regions points pick; and Mutual Trim: two surfaces cut by each other, each
//! keeping its picked side, extended to meet first when one stops short of the other.

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::{Plane, Seg2, Vec3};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::splitface::{SplitTool, ToolSide};
use crate::surface_extend::{ExtendLimit, ExtendMode, ExtendOptions};
use crate::{KernelError, Result};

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
    sheet_trim(body, sheet, keep)?.ok_or_else(|| {
        KernelError::Invalid(if sheet.is_surface() {
            "the cutting surface does not part this surface: it misses it, only touches it, or ends inside it".into()
        } else {
            "the cutting solid does not part this surface: the surface lies wholly inside or outside it, or only touches it".into()
        })
    })
}

/// [`trim_sheet_keep`]'s trim, `None` where the sheet separates no region of `body` (it misses
/// it, only touches it, or ends inside a face), as [`split_sheet_where_it_cuts`] tells it. A
/// point to keep on the cut is refused as invalid input, in words that say what to do. A tool
/// that is no surface is a solid, whose boundary cuts ([`solidcraft_smlib::Brep::trim_sheet_by_solid`]):
/// `None` too where keeping a side would keep every region.
fn sheet_trim(body: &Body, sheet: &Body, keep: TrimKeep) -> Result<Option<Body>> {
    body.require_brep("trim")?;
    sheet.require_brep("a trim tool")?;
    check_keep(&keep)?;
    if std::ptr::eq(body, sheet) {
        return Err(KernelError::Invalid("a surface cannot trim itself".into()));
    }
    if !body.is_surface() {
        return Err(KernelError::Invalid("a trim by a whole body takes a surface body to trim".into()));
    }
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

/// The error `e` of [`solidcore_ops::trim::trim_sheet_by_solid`], its own refusals in words that
/// say what to do and any other as the kernel's.
fn solid_refusal(e: solidcraft_smlib::Error) -> KernelError {
    use solidcore_ops::trim::{REGION_ON_BOTH_SIDES, SHEET_ON_THE_SOLID_BOUNDARY, SOLID_PICK_ON_THE_BOUNDARY};
    let solidcraft_smlib::Error::Refused(solidcore_ops::Error::Unsupported(why)) = &e else {
        return crate::smlib_error("trim by a solid", e);
    };
    let why: &'static str = why;
    KernelError::Invalid(match why {
        SOLID_PICK_ON_THE_BOUNDARY => {
            format!("{why}: pick a point inside the solid to keep the surface inside it, or outside it to keep the rest")
        }
        SHEET_ON_THE_SOLID_BOUNDARY => {
            format!("{why}, so its side can't be told: pick the parts to keep with a list of points instead")
        }
        // One uncut piece: a list of points could only keep or drop it whole.
        REGION_ON_BOTH_SIDES => format!("{why}: the solid did not cut it where it crosses the solid's boundary"),
        _ => return crate::smlib_error("trim by a solid", e),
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
    Ok(face_sides(split, &side)?.into_iter().map(|x| (x >= 0.0) == (want >= 0.0)).collect())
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
    let history = split.history().ok_or_else(|| KernelError::Failed("mutual trim: the cut surface has no history".into()))?;
    let side = ToolSide::of(tool, x)?;
    let touch = touch_of(x);
    crate::splitface::regions_where(split, |k, e| {
        let made = history.edges.get(k).is_none_or(|p| !p.origins.iter().any(|o| matches!(o, crate::history::EdgeOrigin::Edge { .. })));
        if made {
            return Ok(true);
        }
        let curve = ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("trim: an edge's curve: {err}")))?;
        let [t0, t1] = e.interval;
        let at: Vec<Vec3> = [0.25, 0.5, 0.75].iter().filter_map(|s| curve.point(t0 + (t1 - t0) * s)).collect();
        Ok(at.len() == 3 && at.iter().all(|p| side.at(*p).abs() <= touch))
    })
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
    const NAME: &str = "the extrude To Next";
    use solidcore_ops::stop::{NextFace, ToNext};
    let _span = solidcraft_profile::span("kernel", "extrude_to_next");
    prism.require_brep("extrude To Next")?;
    let no_form = || KernelError::Failed(format!("{NAME}: a body has no solidcore form"));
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
    let tools: Vec<(&solidcore_ops::Body, &solidcore_ops::Order)> = forms.iter().map(|f| (&f.0, &f.1)).collect();
    let found = stopped(NAME, || solidcore_ops::stop::extrude_to_next(&form.0, &form.1, &tools, [along.x, along.y, along.z]))?;
    let body_of = |k: usize| given.get(k).copied().ok_or_else(|| KernelError::Internal(format!("{NAME}: no body {k}")));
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

/// For each point, the face of `body` nearest it (the regions are not read): by the exact
/// distance to the trimmed faces, however far the point is ([`exact_nearest_faces`]), else (a
/// body without solidcore form) over one tessellation, by the
/// triangles' corners and middles. A display triangle's corners are no measure of how near its
/// face is: two pieces of a long plane cut from one corner share that corner, and a point inside
/// the short piece can lie as near the long one's corners.
fn nearest_faces(body: &Body, at: &[Vec3], _region: &[usize]) -> Result<Vec<usize>> {
    if let Some(faces) = exact_nearest_faces(body, at)?.into_iter().collect::<Option<Vec<usize>>>() {
        return Ok(faces);
    }
    let m = body.mesh(&crate::MeshTolerance::chord(body.size() * 2e-3))?;
    at.iter()
        .map(|p| {
            let mut best: Option<(f64, u32)> = None;
            for (t, f) in m.triangles.iter().zip(&m.tri_face) {
                let Some([a, b, c]) = m.tri(t) else { continue };
                let d = ((a + b + c) / 3.0).dist(*p).min(a.dist(*p)).min(b.dist(*p)).min(c.dist(*p));
                if best.is_none_or(|(x, _)| d < x) {
                    best = Some((d, *f));
                }
            }
            best.map(|(_, f)| f as usize).ok_or_else(|| KernelError::Invalid("no face there".into()))
        })
        .collect()
}

/// How many points one kernel pass measures: a pass holds a distance per face for each of them.
const PICKS_PER_PASS: usize = 64;

/// For each point, the face of `body` nearest it by its exact distance (the first of equals).
/// `None` for a body without solidcore form, or a point the kernel can't measure: the caller has
/// the display triangles for those. An error only for a call stopped part way
/// ([`stopped_part_way`]), which says nothing of the body.
pub(crate) fn exact_nearest_faces(body: &Body, at: &[Vec3]) -> Result<Vec<Option<usize>>> {
    let mut out = Vec::with_capacity(at.len());
    for points in at.chunks(PICKS_PER_PASS) {
        match nearest_in_passes(body, points)? {
            Some(faces) => out.extend(faces),
            // One point the kernel can't measure fails the pass for all: each is asked alone.
            None if points.len() > 1 => {
                for p in points {
                    out.push(nearest_in_passes(body, std::slice::from_ref(p))?.and_then(|f| f.first().copied().flatten()));
                }
            }
            None => out.push(None),
        }
    }
    Ok(out)
}

/// [`exact_nearest_faces`] of `points` together, `None` where the kernel can't measure them all.
///
/// The kernel measures only the faces whose box is within the reach asked, so the points are
/// asked at a growing reach ([`crate::body::nearest_reaches`]): a face found within the reach is
/// nearer than every face skipped. A point no reach answers is asked last at its distance to the
/// far corner of the body's box, with room to spare, past which no face lies.
fn nearest_in_passes(body: &Body, points: &[Vec3]) -> Result<Option<Vec<Option<usize>>>> {
    if points.iter().any(|p| !p.is_finite()) {
        return Ok(None);
    }
    let form = match body.ops_body_result("nearest face", || KernelError::Invalid("nearest face: a mesh body".into())) {
        Ok(form) => form,
        Err(_) if body.ops_settled() => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut out = vec![None; points.len()];
    let mut open: Vec<(usize, Vec3)> = points.iter().copied().enumerate().collect();
    // A skipped face may measure nearer than its box by its edges' tolerance (an imported edge's
    // may be larger than the body's): a face that close to the reach is asked again farther.
    let slack = body.record().edges.iter().map(|e| e.tolerance).fold(body.tolerance(), f64::max);
    let mut ask = |open: &mut Vec<(usize, Vec3)>, reach: f64, within: f64| -> Result<bool> {
        let at: Vec<Vec3> = open.iter().map(|(_, p)| *p).collect();
        let Some(found) = body.measured_nearest_faces(&at, reach)? else { return Ok(false) };
        let mut left = Vec::new();
        for (&(i, p), nearest) in open.iter().zip(found) {
            match nearest.filter(|(d, _)| *d <= within) {
                Some((_, face)) => {
                    if let Some(slot) = out.get_mut(i) {
                        *slot = Some(face);
                    }
                }
                None => left.push((i, p)),
            }
        }
        *open = left;
        Ok(true)
    };
    let size = body.size().max(1.0);
    for reach in crate::body::nearest_reaches(size).into_iter().take_while(|r| *r < size) {
        if open.is_empty() {
            break;
        }
        if !ask(&mut open, reach, reach - slack)? {
            return Ok(None);
        }
    }
    if !open.is_empty() {
        let bounds = match form.0.bounds() {
            Ok(bounds) => bounds,
            Err(e) if stopped_part_way(&e) => return Err(crate::body::ops_failure("nearest face", e)),
            Err(_) => return Ok(None),
        };
        let mut far = 0.0_f64;
        for (_, p) in &open {
            let Ok(d) = solidcore_ops::measure::box_max_distance_to_point(bounds.0, bounds.1, [p.x, p.y, p.z]) else { return Ok(None) };
            far = far.max(d);
        }
        let reach = far + size;
        if !ask(&mut open, reach, reach)? {
            return Ok(None);
        }
    }
    Ok(Some(out))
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

/// Two surface bodies trimmed by each other, `a` keeping what `keep_a` says and `b` what `keep_b`
/// says. Each is cut where the other meets it, on every face it crosses: by the other's surface
/// (extended) when the other is one face, or several faces all on one surface (coplanar stitched
/// patches); else, when the other's faces lie on several surfaces (an extrude of several
/// segments, a sheet with a bent extension), by the other's whole sheet as it is, as Trim by a
/// cutting sheet cuts ([`trim_sheet_keep`]). Such a sheet that meets a surface only inside it,
/// without parting it, is refused. A surface that stops short of the other is extended to meet it
/// when `extend` is set, else that is an error: naturally, its side nearest the other, up to the
/// other's surface, or up to the other's sheet as it is once that is extended itself
/// ([`mutual_trim_noted`] extends further sides too). One that
/// ends on the other is kept whole. The results' histories are over `[a]` and `[b]`: each face is
/// the face it is a piece of, or an extension of.
pub fn mutual_trim(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, extend: bool) -> Result<(Body, Body)> {
    trimmed(a, b, keep_a, keep_b, extend, None)
}

/// [`mutual_trim`] as the Mutual Trim tool runs it: a surface whose faces lie on several
/// surfaces cuts only where it reaches, so every other side of it that heads toward the other and
/// meets it is extended with the nearest one ([`reach`]). Also says of `a` and of `b` whether it
/// was extended while another side of it that heads toward the other could not be, and was left as
/// it was.
///
/// A further side can also be what makes the trim fail: its cut ends inside the other surface, or
/// it already touches the end by which that one has to be extended. Where the trim fails with one
/// extended, it is made with the nearest sides only, as [`mutual_trim`] makes it, and the further
/// ones count as left as they were. The first failure stays where that fails too.
pub fn mutual_trim_noted(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, extend: bool) -> Result<(Body, Body, [bool; 2])> {
    use crate::surface_extend::stopped;
    let mut further = [Further::default(); 2];
    let refused = match trimmed(a, b, keep_a, keep_b, extend, Some(&mut further)) {
        Ok((ta, tb)) => return Ok((ta, tb, further.map(|f| f.left))),
        Err(e) => e,
    };
    if stopped() || !further.iter().any(|f| f.tried) {
        return Err(refused);
    }
    match trimmed(a, b, keep_a, keep_b, extend, None) {
        Ok((ta, tb)) => Ok((ta, tb, further.map(|f| f.left || f.tried))),
        Err(e) if stopped() => Err(e),
        Err(_) => Err(refused),
    }
}

/// What an earlier cut left of the surface `sheet` (`part`, or `sheet` itself where none has been
/// made), cut by `tool` as [`mutual_trim_noted`] cuts it, keeping what `keep` says: one step of a
/// trim of several surfaces, each cut by every other in turn (#41914). `sheet` is asked whether it
/// reaches the tool, not `part`: where it does, a part the tool passes by stays as it is, as the cut
/// runs through what is already gone, less its pieces on the other side of the tool than the one
/// point to keep. Where it does not, `part` and the tool are trimmed as two surfaces are
/// (`keep_tool` is what the tool keeps), and the first `bool` says so: `part` may then be extended
/// past an earlier cut. The others say of `part` and of `tool` whether a side was left as it was.
/// The result's history is over `[part]`.
pub fn mutual_trim_part(
    part: &Body,
    sheet: &Body,
    tool: &Body,
    keep: TrimKeep,
    keep_tool: TrimKeep,
    extend: bool,
) -> Result<(Body, bool, [bool; 2])> {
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
            return Ok((acted(part, &on_tool, met, keep, extend, "first")?, false, [false; 2]));
        }
    } else {
        match meet(part, tool, one, keep, "first")? {
            Meet::Cut(cut) => return Ok((*cut, false, [false; 2])),
            Meet::Ends => return Ok((whole(part), false, [false; 2])),
            Meet::Reaches | Meet::Short => {}
        }
    }
    if !matches!(miss(sheet, tool, one)?, Miss::None) {
        let (cut, _, left) = mutual_trim_noted(part, tool, keep, keep_tool, extend)?;
        return Ok((cut, true, left));
    }
    let dropped = match (one, keep) {
        (true, TrimKeep::Side(p)) => dropped_of(&side_kept(sheet, part, &on_tool, p)?)?,
        _ => Vec::new(),
    };
    Ok((if dropped.is_empty() { whole(part) } else { crate::surfaces::faces_taken_away(part, &dropped)? }, false, [false; 2]))
}

/// The surfaces `a` and `b`, the one that stops short of the other extended to meet it as
/// [`mutual_trim_noted`] extends it (what `keep_a` and `keep_b` keep only says what that trim
/// makes of the other one), and neither cut: `None` for one that needs no extending, or can't be
/// extended. Also says of each whether a side was left as it was. The histories are over `[a]` and
/// `[b]`.
pub fn extended_to_meet(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep) -> Result<([Option<Body>; 2], [bool; 2])> {
    let none = ([None, None], [false; 2]);
    let (of_a, of_b) = match (miss(a, b, on_one_surface(b)), miss(b, a, on_one_surface(a))) {
        (Ok(of_a), Ok(of_b)) => (of_a, of_b),
        (Err(e), _) | (_, Err(e)) if crate::surface_extend::stopped() => return Err(e),
        // How they meet can't be told: the cuts say why.
        _ => return Ok(none),
    };
    let short = |own: Miss, other: Miss| own == Miss::Short || (own == Miss::Beside && other == Miss::None);
    let (a_short, b_short) = (short(of_a, of_b), short(of_b, of_a));
    if !a_short && !b_short {
        return Ok(none);
    }
    match mutual_trim_noted(a, b, keep_a, keep_b, true) {
        Ok((ta, tb, left)) => Ok(([a_short.then_some(ta), b_short.then_some(tb)], left)),
        Err(e) if crate::surface_extend::stopped() => Err(e),
        Err(_) => Ok(none),
    }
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

/// What became of the sides of a surface other than the one nearest the other surface
/// ([`reach`]).
#[derive(Clone, Copy, Default)]
struct Further {
    /// One was extended, or was being tried when the extension failed.
    tried: bool,
    /// One that heads toward the other can't be extended to it, and was left as it was.
    left: bool,
}

/// [`mutual_trim`], extending every side that heads toward the other where `further` is given
/// ([`mutual_trim_noted`]), which then says what became of them on `a` and on `b`; else the
/// nearest only.
fn trimmed(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, extend: bool, further: Option<&mut [Further; 2]>) -> Result<(Body, Body)> {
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
        return mutual_trim_faces(a, b, keep_a, keep_b, extend);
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
    for (m, name) in [(&ma, "first"), (&mb, "second")] {
        if matches!(m, Meet::Short) && !extend {
            return Err(short_of(name));
        }
    }
    // A surface short of one surface is extended up to that surface, which nothing here changes;
    // one short of a sheet, up to that sheet as it is once extended itself. So the surface whose
    // tool is one surface goes first (`a` when both are sheets).
    let (of_a, of_b) = match further {
        Some([of_a, of_b]) => (Some(of_a), Some(of_b)),
        None => (None, None),
    };
    let (ea, eb) = if one_b || !one_a {
        let ea = reach(a, &ma, b, one_b, b, of_a, "first")?;
        let eb = reach(b, &mb, a, one_a, ea.as_ref().unwrap_or(a), of_b, "second")?;
        (ea, eb)
    } else {
        let eb = reach(b, &mb, a, one_a, a, of_b, "second")?;
        let ea = reach(a, &ma, b, one_b, eb.as_ref().unwrap_or(b), of_a, "first")?;
        (ea, eb)
    };
    let ta = kept(a, ma, ea.as_ref(), eb.as_ref(), keep_a, "first")?;
    let tb = kept(b, mb, eb.as_ref(), ea.as_ref(), keep_b, "second")?;
    Ok((ta, tb))
}

/// [`mutual_trim`] of two one-face surfaces, by the rule the multi-face path keeps: a surface
/// short of the other is grown up to it first, and the other is then cut by it as grown (a
/// B-spline grown is no longer the surface it was, so the other is cut where the grown one
/// actually crosses it). Two that both reach are each cut by the other as it is. An extended
/// face is the face it was ([`crate::extend_surface`]), so the grown surface is still one face.
fn mutual_trim_faces(a: &Body, b: &Body, keep_a: TrimKeep, keep_b: TrimKeep, extend: bool) -> Result<(Body, Body)> {
    let on_a = SplitTool::Face { body: b, face: 0 };
    let on_b = SplitTool::Face { body: a, face: 0 };
    let ra = relation(a, &on_a)?;
    if matches!(ra, Relation::Short) {
        let ga = grown(a, &on_a, extend, "first")?;
        let tb = cut_by(b, &SplitTool::Face { body: &ga, face: 0 }, keep_b, extend, "second")?;
        return Ok((ga, tb));
    }
    let rb = relation(b, &on_b)?;
    if matches!(rb, Relation::Short) {
        let gb = grown(b, &on_b, extend, "second")?;
        let ta = cut_by(a, &SplitTool::Face { body: &gb, face: 0 }, keep_a, extend, "first")?;
        return Ok((ta, gb));
    }
    Ok((acted(a, &on_a, ra, keep_a, extend, "first")?, acted(b, &on_b, rb, keep_b, extend, "second")?))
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
/// is refused, or `x` ends on it (every face of the sheet touches `x` only on its boundary, at a
/// corner or along an edge). Apart, `x` stops short, unless it reaches the surface (extended) of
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
/// where it does not: naturally, its side nearest the other ([`sides`]), up to the surface
/// (extended) of `other` where it lies on one surface (`one`), or else up to `sheet` (`other`,
/// extended itself where it stopped short) as it is. Nearest is by the edges' middles: their
/// exact offset from the surface, or their exact distance from the sheet's faces.
///
/// With `further`, and `x`'s faces on several surfaces, `x` cuts the other only where it reaches, so
/// an end left short makes no cut: every other side that shares no corner with a side already
/// extended, heads toward the other ([`heads_toward`]) and meets `sheet` itself, not only its
/// surface past its ends ([`lands_on`]), is extended too, and `further` says so, and where one of
/// those can't be. A refused extension (no side reaches) says which surface it was.
fn reach(x: &Body, m: &Meet, other: &Body, one: bool, sheet: &Body, mut further: Option<&mut Further>, name: &str) -> Result<Option<Body>> {
    if !matches!(m, Meet::Short) {
        return Ok(None);
    }
    let named = |e: KernelError| match e {
        KernelError::Invalid(why) => KernelError::Invalid(format!("the {name} surface can't be extended to meet the other one: {why}")),
        e => e,
    };
    let tool = SplitTool::Face { body: other, face: 0 };
    let side = if one { Some(ToolSide::of(&tool, x)?) } else { None };
    let faces: Vec<usize> = (0..sheet.face_count()).collect();
    let gap = |p: Vec3| -> Result<f64> {
        match &side {
            Some(side) => Ok(side.at(p).abs()),
            None => Ok(crate::distance::point_closest(p, sheet, crate::distance::Members::Faces(&faces))?.ok_or_else(unmeasured)?.distance),
        }
    };
    let options = natural(if one { ExtendLimit::UpTo(&tool) } else { ExtendLimit::UpToBody(sheet) });
    let every = further.is_some() && !on_one_surface(x);
    let mut picked: Vec<Vec3> = Vec::new();
    let mut corners: Vec<u32> = Vec::new();
    let mut out = None;
    let mut refused = None;
    let mut missed = false;
    let mut more = false;
    for (k, s) in sides(x, gap)?.into_iter().enumerate() {
        if k > 0 && (!every || s.corners.iter().any(|v| corners.contains(v))) {
            continue;
        }
        if k > 0
            && let Some(further) = further.as_deref_mut()
        {
            further.tried = true;
        }
        let heads = if k == 0 { Some(true) } else { heads_toward(x, &s.mids, gap)? };
        if heads == Some(false) {
            continue;
        }
        let mut with = picked.clone();
        with.extend_from_slice(&s.mids);
        match crate::extend_surface(x, &with, &options) {
            Ok(extended) => {
                if k > 0
                    && let Some(side) = &side
                    && !lands_on(&extended, out.as_ref().unwrap_or(x), side, sheet, &faces)?
                {
                    missed |= heads.is_some();
                    continue;
                }
                more |= k > 0;
                picked = with;
                corners.extend(s.corners);
                out = Some(extended);
            }
            Err(e) if crate::surface_extend::halts(&e) => return Err(named(e)),
            Err(e) => {
                // Nothing is said of a side whose heading can't be told.
                missed |= heads.is_some();
                refused.get_or_insert(e);
            }
        }
        if !every {
            break;
        }
    }
    match (out, refused) {
        (Some(out), _) => {
            if let Some(further) = further {
                *further = Further { tried: more, left: missed };
            }
            Ok(Some(out))
        }
        (None, Some(e)) => Err(named(e)),
        (None, None) => Err(KernelError::Invalid("the surface has no boundary edge to extend".into())),
    }
}

/// Whether the side by which `extended` runs on past `before`, up to the surface `side`, ends on
/// `sheet` itself (its faces `faces`): one of the boundary edges `extended` has on that surface, and
/// `before` has not, touches them. A flat side can meet the surface far past the end of the sheet,
/// where it would cut nothing. `false` too where it can't be measured.
fn lands_on(extended: &Body, before: &Body, side: &ToolSide, sheet: &Body, faces: &[usize]) -> Result<bool> {
    let touch = touch_of(extended);
    let (now, was) = (boundary(extended)?, boundary(before)?);
    let ends: Vec<usize> = now
        .ids
        .iter()
        .zip(&now.edges)
        .filter(|(_, (mid, _))| side.at(*mid).abs() <= touch && !was.edges.iter().any(|(m, _)| (*m - *mid).len() <= touch))
        .map(|(id, _)| *id)
        .collect();
    match crate::distance::edges_closest(extended, &ends, sheet, crate::distance::Members::Faces(faces)) {
        Ok(found) => Ok(found.is_some_and(|d| d.distance <= touch)),
        Err(e) if crate::surface_extend::halts(&e) => Err(e),
        Err(_) => Ok(false),
    }
}

/// Whether the side of `x` with edge middles `mids` heads toward the other surface: pushed out by
/// a little, the boundary nearest one of those middles is nearer it by `gap`. The push is a
/// thousandth of `x`'s size, and no more than half the gap of any middle off the other, so that it
/// never passes through it. A side lying on the other heads nowhere; `None` for one that can't be
/// pushed out, whose heading can't be told.
fn heads_toward(x: &Body, mids: &[Vec3], gap: impl Fn(Vec3) -> Result<f64>) -> Result<Option<bool>> {
    let touch = touch_of(x);
    let gaps = mids.iter().map(|m| gap(*m)).collect::<Result<Vec<_>>>()?;
    let Some(least) = gaps.iter().copied().filter(|g| *g > touch).min_by(f64::total_cmp) else { return Ok(Some(false)) };
    let step = (x.size() * 1e-3).min(0.5 * least);
    let pushed = match crate::extend_surface(x, mids, &natural(ExtendLimit::Distance(step))) {
        Ok(pushed) => boundary(&pushed)?,
        Err(e) if crate::surface_extend::halts(&e) => return Err(e),
        Err(_) => return Ok(None),
    };
    for (m, was) in mids.iter().zip(gaps) {
        let Some((to, _)) = pushed.edges.iter().min_by(|a, b| (a.0 - *m).len().total_cmp(&(b.0 - *m).len())) else { continue };
        if gap(*to)? < was - step * 1e-3 {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// Surface `x` extended up to the one-face sheet `face`, as [`mutual_trim`] extends it, where it
/// stops short of that face's surface; `None` where it meets it as it is.
pub(crate) fn extended_to_face(x: &Body, face: &Body) -> Result<Option<Body>> {
    let m = match face_meet(x, &SplitTool::Face { body: face, face: 0 }, false)? {
        FaceMeet::Short => Meet::Short,
        FaceMeet::Split(_) | FaceMeet::Ends => return Ok(None),
    };
    reach(x, &m, face, true, face, None, "first")
}

/// A natural extension of the edges picked, with their neighbours, up to `limit`.
fn natural(limit: ExtendLimit<'_>) -> ExtendOptions<'_> {
    ExtendOptions { mode: ExtendMode::Natural, limit, neighbours: true, angle: 0.0 }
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
        Relation::Short => grown(x, tool, extend, name),
    }
}

/// `x` (the `name` surface) extended naturally up to `tool` at its edge nearest it, which it
/// stops short of; refused without `extend`.
fn grown(x: &Body, tool: &SplitTool, extend: bool, name: &str) -> Result<Body> {
    if !extend {
        return Err(short_of(name));
    }
    let side = ToolSide::of(tool, x)?;
    let (_, edge) = nearest_boundary_edge(x, |p| Ok(side.at(p).abs()))?;
    crate::extend_surface(x, &[edge], &natural(ExtendLimit::UpTo(tool)))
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
/// its interval) and its two vertices, and its index (`ids`), and the points its interval ends at
/// (`ends`, the corners); the vertices where an edge two faces share ends (`joins`), and the
/// middle of each such edge (`seams`) with the faces that use it (`seam_faces`, one list each).
struct Boundary {
    edges: Vec<(Vec3, [u32; 2])>,
    ids: Vec<usize>,
    ends: Vec<Vec3>,
    joins: Vec<u32>,
    seams: Vec<Vec3>,
    seam_faces: Vec<Vec<usize>>,
}

fn boundary(x: &Body) -> Result<Boundary> {
    let record = crate::native::shared_brep_record(x)?;
    let mut b = Boundary { edges: Vec::new(), ids: Vec::new(), ends: Vec::new(), joins: Vec::new(), seams: Vec::new(), seam_faces: Vec::new() };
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
            b.edges.extend(mid.map(|m| (m, e.vertices)));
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

/// A side of a surface's boundary: an edge and the boundary edges that run on from it across the
/// joins of its faces (at an end of it where an edge two faces share ends, the one other boundary
/// edge there), so that it is extended all along, not on one face.
struct Side {
    /// The middle of each of its edges.
    mids: Vec<Vec3>,
    /// The vertices its edges end at.
    corners: Vec<u32>,
    /// The least `gap` of its middles.
    gap: f64,
}

/// The sides of surface `x`: first the one with the boundary edge nearest the other surface, by
/// `gap` ([`nearest_of`]), then the rest, nearest first.
fn sides(x: &Body, gap: impl Fn(Vec3) -> Result<f64>) -> Result<Vec<Side>> {
    let b = boundary(x)?;
    let (_, nearest) = nearest_of(&b.edges, &gap)?;
    let mut seen: Vec<usize> = Vec::new();
    let mut out: Vec<Side> = Vec::new();
    for first in std::iter::once(nearest).chain(0..b.edges.len()) {
        if seen.contains(&first) {
            continue;
        }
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
        let mut side = Side { mids: Vec::new(), corners: Vec::new(), gap: f64::INFINITY };
        for (mid, ends) in run.iter().filter_map(|k| b.edges.get(*k)) {
            side.mids.push(*mid);
            side.corners.extend(ends);
            side.gap = side.gap.min(gap(*mid)?);
        }
        seen.extend(run);
        out.push(side);
    }
    if let Some(rest) = out.get_mut(1..) {
        rest.sort_by(|a, b| a.gap.total_cmp(&b.gap));
    }
    Ok(out)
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

    /// One pick on each of the 40 faces of a zigzag sheet, a tenth in from a fold, measures only the
    /// faces near it (all 40 for every pick would be 1600), and picks the face it lies on; a pick
    /// the kernel can't measure is `None` and leaves the others' answers.
    #[test]
    fn many_picks_measure_only_the_faces_near_them() {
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
        let before = crate::body::PICK_SOLVES.with(std::cell::Cell::get);
        assert_eq!(exact_nearest_faces(&sheet, &picks).unwrap(), on);
        let solves = crate::body::PICK_SOLVES.with(std::cell::Cell::get) - before;
        assert!((n..=4 * n).contains(&solves), "{solves} exact distances for {n} picks");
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
        let law = ExtendOptions { mode: ExtendMode::Law, limit: ExtendLimit::Distance(5.0), neighbours: true, angle: 0.0 };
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
                let (cut, apart, _) = mutual_trim_part(&part, &v, tool, keep, whatever, false).unwrap();
                assert!(!apart, "the V reaches both");
                part = cut;
            }
            let want = 50.0 * 2.0_f64.sqrt();
            assert!((area(&part) - want).abs() < 1e-9 * want && part.face_count() == 1, "{}", area(&part));
            assert_eq!(part.history().unwrap().faces.len(), 1);
        }
        // The part left of y = 5 lies on one side of x = 1: a point on the other keeps nothing.
        let (tops, ..) = mutual_trim_part(&v, &v, &across, TrimKeep::Regions(&[Vec3::new(-8.0, 8.0, 5.0)]), whatever, false).unwrap();
        assert!(mutual_trim_part(&tops, &v, &along, TrimKeep::Side(Vec3::new(8.0, 8.0, 5.0)), whatever, false).is_err());
        // A sheet the V itself doesn't reach is refused, not passed by.
        let far = rect(&Plane { origin: Vec3::new(0.0, 30.0, 0.0), x: Vec3::X, y: Vec3::Z }, -20.0, 0.0, 20.0, 10.0);
        let e = mutual_trim_part(&tops, &v, &far, keep, whatever, false).unwrap_err().to_string();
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
            let (ts, tf, missed) = mutual_trim_noted(sheet, floor, kw, TrimKeep::Side(at), true).unwrap();
            assert!(rel(area(&ts), both) < 1e-6 && rel(area(&tf), want) < 1e-6, "{} {} vs {both} {want}", area(&ts), area(&tf));
            assert!(measure(&ts).unwrap().bbox.min.z > -1e-6);
            assert_eq!(missed, [false, false]);
        }
        let arc = Seg2::Arc { center: Vec2::new(3.0, 5.0), radius: 3.0 * 2.0_f64.sqrt(), start: 3.0 * PI / 4.0, sweep: -PI };
        let hooked = folded(vec![line((-7.0, 1.0), (0.0, 8.0)), arc]);
        let (tf, ts, missed) = mutual_trim_noted(&wide, &hooked, TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)), kw, true).unwrap();
        let want = 6.0 * 2.0_f64.sqrt() * (8.0 + 3.0 * PI);
        assert!(rel(area(&ts), want) < 1e-6 && rel(area(&tf), 168.0) < 1e-6, "{} {} vs {want}", area(&ts), area(&tf));
        assert_eq!(missed, [false, true]);
        // Ends a hair above the floor, at 0.002 and 0.0015: (−6, 0.002) (0, 8) (5, 0.0015). Run on
        // to z = 0 the legs end at x = −6·8/7.998 = −48/7.998 and x = 5·8/7.9985 = 40/7.9985; the
        // sheet is 6 times the legs' lengths from (0, 8), the floor 6 times the width between.
        let near = folded(vec![line((-6.0, 0.002), (0.0, 8.0)), line((0.0, 8.0), (5.0, 0.0015))]);
        let (x0, x1) = (48.0 / 7.998, 40.0 / 7.9985);
        let (sheet_area, floor_area) = (6.0 * ((x0 * x0 + 64.0_f64).sqrt() + (x1 * x1 + 64.0_f64).sqrt()), 6.0 * (x0 + x1));
        let (ts, tf, missed) = mutual_trim_noted(&near, &wide, kw, TrimKeep::Side(Vec3::new(0.0, 5.0, 0.0)), true).unwrap();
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
        let (ts, tf, missed) = mutual_trim_noted(&sheet, &floor, ks, kf, true).unwrap();
        assert!(rel(area(&ts), sheet_area) < 1e-6 && rel(area(&tf), floor_area) < 1e-6, "{} {} vs {sheet_area} {floor_area}", area(&ts), area(&tf));
        assert_eq!(missed, [true, false]);
        let (tf, ts, missed) = mutual_trim_noted(&floor, &sheet, kf, ks, true).unwrap();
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
            let (ts, tf, missed) = mutual_trim_noted(&sheet, &floor, ks, kf, true).unwrap();
            assert!(rel(area(&ts), want[0]) < 1e-6 && rel(area(&tf), want[1]) < 1e-6, "{} {} vs {want:?}", area(&ts), area(&tf));
            assert_eq!(missed, [true, false]);
            let (tf, ts, missed) = mutual_trim_noted(&floor, &sheet, kf, ks, true).unwrap();
            assert!(rel(area(&ts), want[0]) < 1e-6 && rel(area(&tf), want[1]) < 1e-6, "{} {} vs {want:?}", area(&ts), area(&tf));
            assert_eq!(missed, [false, true]);
        }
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
}
