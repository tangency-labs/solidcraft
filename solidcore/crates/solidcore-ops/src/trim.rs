//! Trim: a face cut along curves into regions with interior points, a sheet cut by another
//! complete sheet into picked connected regions (or split into all of them), faces discarded
//! from a body, and a body cut along curves dropped square onto its faces, keeping the regions
//! points pick.
//!
//! A face is cut by the kernel's merge of curves on a surface (`MergeCurvesOnSurface`, as
//! `SmBrep::ProjectAndTrim` merges its projections): the curves, each within the tolerance of
//! the face's surface (as [`crate::sweep::project_curves`] makes them), become edges of the face,
//! and each run of them that closes, on itself or on the face's boundary, splits off a face. A
//! curve the merge leaves hanging (an open curve whose end reaches neither the boundary nor
//! another curve) is refused, as is a cut that splits nothing. Each region's point is the
//! kernel's interior point of its face (`SmApiFaceInternalPoint`). Faces are taken out by the
//! kernel's `SmBrep::RemoveFaces`, with the edges and vertices only they used.
//!
//! Faces are cut again along the edges of an earlier cut ([`split_faces_along_edges`]), as many of
//! them as an application picks, each edge's curve over its own interval merged into its face: a
//! cut that split a face along two lines is made along one of them alone, on any surface.
//!
//! A sheet is cut by the boolean's imprint of both trimmed boundaries, with its common edge
//! identities delimiting connected regions. Exact distances to the trimmed faces pick regions
//! to retain; the remaining faces are removed with the same operation. A split keeps every
//! region, each as its own copy with the other regions' faces removed. A closed solid cuts a
//! sheet the same way, its boundary the cutter; then a point may also keep every region on its
//! side of the solid, each region's side the kernel's classification of the interior points of
//! its faces against the solid.
//!
//! A body is cut along dropped curves face by face and chain by chain (a chain: curves that
//! meet end to end): the kernel's drop of a chain's curves square onto the face's surface
//! ([`crate::sweep::drop_curves`]), merged as above into the face and into each piece earlier
//! chains cut off it. A chain that bounds nothing on a face leaves the face as it was; one that
//! bounds nothing on any face is refused, and so is a curve the kernel drops onto no face. The cut
//! lines are the edges the merges made, whole or split by a later cut: the body's own edges
//! are tagged before the first cut, the kernel's splits carry the tag, and an edge without it
//! is a cut line. The cut body's faces fall into regions (faces that meet at an edge that is
//! not a cut line are in one region), a point picks the region of the face nearest it (the
//! kernel's distance to the face as it is trimmed), and the faces of the regions no point
//! picks are taken out.
//!
//! Edges are cut at parameters or points by the kernel's split (`MakeVertexSplitEdge`), on a
//! sheet or a solid ([`split_edges`]), with each cut's vertex and each cut edge's pieces named
//! by record index; where a cut would fall is the split's own near-end test, asked without
//! cutting ([`edge_cut_lands`]). [`split_edges_at`] is the boolean's crease split, kept on its
//! own solid-only contract.
//!
//! Faces are record indices ([`Order`]). Ops sequences the kernel's calls and compares what they
//! return; it computes nothing. Every operation works on a copy: its operands are unchanged.

use std::collections::{BTreeMap, HashSet};

use cad_geom::disjoint::root;
use solidcore::blend::feature_executive::{EndCap, FeatureExecutive, RebuildBrepType};
use solidcore::blend::fillet_removal::ring::bands_left_without_area;
use solidcore::boolean::api_brep::boolean_with_curves;
use solidcore::boolean::operand_tolerances::matched_tolerances;
use solidcore::curve::curve::Curve as KCurve;
use solidcore::curve::from_parameters::RecordParameters;
use solidcore::geom::a_object::BooleanOperation;
use solidcore::geom::tol::are_same_to_tol;
use solidcore::kernel::Grazes;
use solidcore::kernel::Kernel;
use solidcore::mass::integrator::properties::{partition_face, sheet_face};
use solidcore::nurbs::b_spline_curve_n_lib::TrimMode;
use solidcore::offset::offset_faces::close_openings;
use solidcore::query::api_queries::face_internal_point;
use solidcore::topology::brep::p1 as brep_p1;
use solidcore::topology::brep::p10::merge_curves_on_surface;
use solidcore::topology::brep::p2::{is_manifold_solid, is_sheets};
use solidcore::topology::brep::p3::{
    brep_copy, brep_copy_mapped, edit_brep, with_kernel_callbacks,
};
use solidcore::topology::brep::p5::remove_faces_notified;
use solidcore::topology::brep::p9::{split_lands, SplitLands};
use solidcore::topology::edgeuse::p1::edge_is_lamina;
use solidcore::topology::face::p4 as face_p4;
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::topology::{edge, vertex, Brep, EdgeId, FaceId, NamingScheme, VertexId};
use solidcore::{EntityRef, SolidError};

use crate::body::{finish, finish_proved, Body, Expect};
use crate::check::CheckLevel;
use crate::error::status;
use crate::history::{self, History, Made};
use crate::order::{self, Order};
use crate::session::{holding_grazes, read_body, run_on, run_taking, with_body};
use crate::split::{copies_of, curve_ref, MAX_FACES};
use crate::sweep::{dropped_on, kernel_curves, tolerance_ok, Curve};
use crate::{Error, PointClass, Result};

/// The most curves one cut takes.
pub const MAX_CURVES: usize = 4096;

/// The most points one whole-sheet trim takes.
pub const MAX_REGION_PICKS: usize = 10_000;

/// The most points one trim picks the regions it keeps by.
pub const MAX_PICKS: usize = 10_000;

/// Why [`trim_by_dropped_curves`] refuses a curve the kernel's drop lands on no face.
const CURVE_LANDS_NOWHERE: &str = "a curve drops onto no face of the body";

/// Why [`trim_sheet`] refuses a point as near one region as another, as its
/// [`Error::Unsupported`] carries it: a caller that words this refusal itself compares with it.
pub const SHEET_PICK_ON_A_CUT: &str = "a point to keep is on the cut between regions";

/// Why [`trim_sheet_by_solid`] refuses a point to keep the side of that is on the solid's
/// boundary, as its [`Error::Unsupported`] carries it.
pub const SOLID_PICK_ON_THE_BOUNDARY: &str = "a point to keep is on the solid's boundary";

/// Why [`trim_sheet_by_solid`] refuses a region of the sheet that lies on the solid's boundary
/// (every interior point of its faces is on it), as its [`Error::Unsupported`] carries it.
pub const SHEET_ON_THE_SOLID_BOUNDARY: &str = "a part of the surface lies on the solid's boundary";

/// Why [`trim_sheet_by_solid`] refuses a region of the sheet with faces both inside and outside
/// the solid (the imprint left a crossing uncut), as its [`Error::Unsupported`] carries it.
pub const REGION_ON_BOTH_SIDES: &str =
    "a part of the surface runs both inside and outside the solid";

/// What cuts a sheet in [`sheet_regions`]: one or more sheets, or a closed solid's boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cutter {
    /// One or more sheets, open or closed ([`is_sheets_open_or_closed`]).
    Sheets,
    /// A closed manifold solid ([`is_manifold_solid`]): its faces as they are.
    Solid,
}

/// What [`trim_sheet_by_solid`] keeps of a sheet the solid cuts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SolidKeep<'a> {
    /// Every region on the side of the solid this point is on: inside its material, or outside.
    Side([f64; 3]),
    /// The regions nearest these points, as [`trim_sheet`] picks them.
    Regions(&'a [[f64; 3]]),
}

impl SolidKeep<'_> {
    /// The points that pick what is kept.
    pub fn points(&self) -> &[[f64; 3]] {
        match self {
            SolidKeep::Side(p) => std::slice::from_ref(p),
            SolidKeep::Regions(at) => at,
        }
    }
}

/// Why [`trim_by_dropped_curves`] refuses a point that picks no one region.
const PICK_ON_A_CUT: &str =
    "a point to keep is as near one region as another (it lies on a cut line): pick inside the region to keep";

/// A region a face was cut into: its face, as an index into the cut body's record (the
/// [`Order`] [`Body::to_record`] gives), and a point inside it, on the face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    /// The region's face, a record index of the cut body.
    pub face: usize,
    /// A point of the face inside its boundary.
    pub inside: [f64; 3],
}

/// The faces of a copy that are `ids` (a body's own faces), through the copy's map; `None`
/// when one has no copy.
fn face_copies(map: &CopyBrepMap<EntityRef>, ids: &[FaceId]) -> Option<Vec<FaceId>> {
    copies_of(map, ids, EntityRef::Face, |e| match e {
        EntityRef::Face(f) => Some(f),
        _ => None,
    })
}

/// Whether one of `faces` has a vertex not in `before` that the cut left hanging: one edge
/// meets it, and that edge's other end is elsewhere (a closed curve's one edge starts and ends
/// at its vertex).
fn hangs(b: &Brep, faces: &[FaceId], before: &HashSet<VertexId>) -> solidcore::Result<bool> {
    for &f in faces {
        for v in face_p4::vertices(b, f, None, false, None)? {
            if before.contains(&v) {
                continue;
            }
            let edges = vertex::edges(b, v, None)?;
            let [e] = edges.as_slice() else {
                continue;
            };
            let (start, end) = edge::start_end_vertices(b, *e)?;
            if start != end {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// What a merge makes of a face: the faces split off it, in the order the merge made them, and
/// the edges of the curves (the cut lines).
type Merged = (Vec<FaceId>, Vec<EdgeId>);

/// `curves` (the kernel's, each on the surface of face `f` within `tolerance`) merged into face
/// `f` of `a`, a body being edited: [`Merged`], or [`Error::CurveDoesNotCut`] when they split
/// nothing off the face or leave a curve hanging in it (`a` is then partly edited: the caller
/// drops it or puts it back).
fn merge_on(
    k: &mut Kernel,
    a: &mut Brep,
    f: FaceId,
    curves: &[KCurve],
    tolerance: f64,
) -> solidcore::Result<Result<Merged>> {
    // the face's own vertices: any other is one the curves made
    let before: HashSet<VertexId> = face_p4::vertices(a, f, None, false, None)?
        .into_iter()
        .collect();
    // the merge's tolerance: the body's, the face's or the curves', whichever is largest (as
    // the kernel's project and trim takes it)
    let mut tol = a.tolerance();
    let face_tol = a.face(f)?.tolerance;
    if face_tol > tol {
        tol = face_tol;
    }
    if tolerance > tol {
        tol = tolerance;
    }
    let editing = a.editing_enabled();
    let doing = k.context.doing_boolean();
    a.set_editing_enabled(true);
    k.context.set_doing_boolean(true);
    // the edits notify through the kernel's callbacks with the body's own attributes, so what
    // an application attached to the face follows each piece
    let merged = with_kernel_callbacks(k, a, |k, a, env| {
        merge_curves_on_surface(k, a, env, &curve_ref, f, tol, curves, None, false)
    });
    a.set_editing_enabled(editing);
    k.context.set_doing_boolean(doing);
    a.refresh_cached_topology();
    // the cut's new edges own their curves under the kernel's identities (it records them),
    // and the check reads the owners by the body's naming
    a.set_naming(NamingScheme::Caller);
    let (made, lines) = match merged {
        Ok(m) => m,
        Err(e) => return Ok(Err(status(e))),
    };
    let mut regions = vec![f];
    regions.extend(&made);
    if made.is_empty() || hangs(a, &regions, &before)? {
        return Ok(Err(Error::CurveDoesNotCut));
    }
    Ok(Ok((made, lines)))
}

/// A face cut in a copy of its body: the copy, and each region's face with the kernel's point
/// inside it.
type Cut = (Brep, Vec<(FaceId, [f64; 3])>);

/// The face cut along `curves` in a copy of the body ([`Cut`]), the face first, then those split
/// off it in the order the merge made them.
fn cut(
    k: &mut Kernel,
    body: &Body,
    src: FaceId,
    curves: &[Curve],
    tolerance: f64,
) -> solidcore::Result<Result<Cut>> {
    let curves = match kernel_curves(k, curves) {
        Ok(c) => c,
        Err(e) => return Ok(Err(e)),
    };
    // the record's face is the body's own: looked up in it, then mapped to its copy (the copy
    // numbers its entities as it builds them)
    let (mut a, f) = {
        let g = body.lock();
        if !g.face_list().contains(&src) {
            return Ok(Err(Error::Argument));
        }
        let (a, map) = brep_copy_mapped(k, &g)?;
        let Some([f]) = face_copies(&map, &[src]).and_then(|v| <[FaceId; 1]>::try_from(v).ok())
        else {
            return Ok(Err(Error::Argument));
        };
        (a, f)
    };
    let made = match merge_on(k, &mut a, f, &curves, tolerance)? {
        Ok((made, _)) => made,
        Err(e) => return Ok(Err(e)),
    };
    let mut regions = vec![f];
    regions.extend(made);
    let mut out = Vec::new();
    for r in regions {
        match face_internal_point(k, &mut a, r) {
            Ok(p) => out.push((r, [p.x, p.y, p.z])),
            Err(e) => return Ok(Err(status(e))),
        }
    }
    Ok(Ok((a, out)))
}

/// A copy of `body` with record face `face` (an index into `order`) cut along `curves`, and
/// the regions the face became, at least two, in record order of the copy, each with a point
/// inside it (for an application to show the regions and pick those to keep). The curves lie
/// on the face's surface within `tolerance` (as [`crate::sweep::project_curves`] makes them,
/// each its curve over its whole parameter range); each closed run of them, on itself or ending
/// on the face's boundary, bounds a region. `body` is unchanged.
///
/// # Errors
/// - [`Error::Argument`]: no curve, more than [`MAX_CURVES`], a curve refused, a tolerance not
///   finite or outside `[1e-9, 1e3)`, or a face past the record's list or not the body's;
/// - [`Error::CurveDoesNotCut`]: a curve left hanging in the face (an open curve whose end
///   reaches neither the face's boundary nor another curve), or curves that split nothing;
/// - [`Error::Exception`]: a region the cut body's record does not list;
/// - the kernel's errors, and those of [`Body::to_record`].
pub fn split_face_by_curves(
    body: &Body,
    order: &Order,
    face: usize,
    curves: &[Curve],
    tolerance: f64,
) -> Result<(Body, Vec<Region>)> {
    if curves.is_empty() || curves.len() > MAX_CURVES || !tolerance_ok(tolerance) {
        return Err(Error::Argument);
    }
    let src = order::face(order, face)?;
    let (b, inside) = run_on("split_face_by_curves", &[("brep", body)], |k| {
        cut(k, body, src, curves, tolerance)
    })??;
    let b = Body::new(b);
    // the regions by their record indices, as the application names faces
    let (_, named) = b.to_record()?;
    let mut regions = Vec::new();
    for (f, p) in inside {
        let Some(i) = named.faces.iter().position(|&x| x == f) else {
            return Err(Error::Exception);
        };
        regions.push(Region { face: i, inside: p });
    }
    regions.sort_by_key(|r| r.face);
    Ok((b, regions))
}

/// A copy of `body` with faces of it cut along edges of `from`, and the result's history over
/// `body`, in the copy's record order. Each of `lines` is a record face of `body` (an index into
/// `order`) and a record edge of `from` (one into `from_order`) that lies on that face's surface,
/// as where `from` is `body` cut along more lines than these: the face is cut along the edge's
/// curve over the edge's interval, all of a face's lines merged into it at once as
/// [`split_face_by_curves`] merges its curves. Each closed run of them, on itself or ending on
/// the face's boundary, splits a face off. Every other face stays as it is, and so do both
/// operands.
///
/// For an application that drops a line of a cut: Surface Extend up to a target that crosses the
/// sheet itself as well as its extension keeps the sheet whole, cut only where the extension ends
/// (tangency-labs/solidcraft#38413).
///
/// # Errors
/// - [`Error::Argument`]: no lines, more than [`MAX_CURVES`], or an index past its record;
/// - [`Error::CurveDoesNotCut`]: a face whose lines leave a curve hanging in it or split nothing
///   off it;
/// - [`Error::Unsupported`]: an edge with no curve (a pole);
/// - the kernel's errors, and those of [`Body::to_record`].
pub fn split_faces_along_edges(
    body: &Body,
    order: &Order,
    from: &Body,
    from_order: &Order,
    lines: &[(usize, usize)],
) -> Result<(Body, History)> {
    const NAME: &str = "split_faces_along_edges";
    if lines.is_empty() || lines.len() > MAX_CURVES {
        return Err(Error::Argument);
    }
    let mut edges: BTreeMap<usize, Vec<EdgeId>> = BTreeMap::new();
    for &(face, line) in lines {
        let line = order::edge(from_order, line)?;
        let of_face = edges.entry(face).or_default();
        if !of_face.contains(&line) {
            of_face.push(line);
        }
    }
    // each face's curves, over their edges' intervals, and the largest tolerance of its edges
    let mut cuts: Vec<(usize, Vec<KCurve>, f64)> = Vec::new();
    for (face, edges) in edges {
        let (curves, tolerance) = read_body(NAME, from, |k, b| {
            let mut curves = Vec::new();
            let mut tolerance = 0.0;
            for e in edges {
                let Some(held) = edge::curve(b, e)? else {
                    return Ok(Err(Error::Unsupported(
                        "cutting a face along an edge that has no curve",
                    )));
                };
                let mut curve = held.copy(k)?;
                let mut span = edge::interval(b, e)?;
                if span != curve.natural_interval() {
                    curve.trim(k, &mut span, TrimMode::Notify)?;
                }
                let of_edge = edge::tolerance(b, e)?;
                if of_edge > tolerance {
                    tolerance = of_edge;
                }
                curves.push(curve);
            }
            Ok(Ok((curves, tolerance)))
        })??;
        cuts.push((face, curves, tolerance));
    }
    let (result, mapped) = body.copy_with_order(order)?;
    let mut picked: Vec<(FaceId, Vec<KCurve>, f64)> = Vec::new();
    for (face, curves, tolerance) in cuts {
        picked.push((order::face(&mapped, face)?, curves, tolerance));
    }
    let history = history::recorded(&result, &mapped, Made::Plain, || {
        with_body(NAME, &result, |k, b| {
            for (face, curves, tolerance) in &picked {
                if let Err(e) = merge_on(k, b, *face, curves, *tolerance)? {
                    return Ok(Err(e));
                }
            }
            Ok(Ok(()))
        })?
    })?;
    Ok((result, history))
}

/// Whether `b` is one or more sheets, each open or closed: [`is_sheets`], or a body whose edges
/// are lamina or manifold and that bounds empty space only (every region beside the infinite one
/// void), as open sheets joined all round make one, alone or beside open ones. A body with
/// material is neither.
fn is_sheets_open_or_closed(k: &mut Kernel, b: &Brep) -> solidcore::Result<bool> {
    if is_sheets(k, b)? {
        return Ok(true);
    }
    let infinite = b.infinite_region();
    let regions = brep_p1::regions(b, None)?;
    if regions.len() < 2 {
        return Ok(false);
    }
    for r in regions {
        if Some(r) != infinite && b.region(r)?.is_void() != 1 {
            return Ok(false);
        }
    }
    if is_manifold_solid(b)? {
        return Ok(true);
    }
    for e in brep_p1::edges(b, None)? {
        if !edge_is_lamina(b, e)? && !edge::is_manifold(b, e)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Sheet `body` imprinted with the complete bounded cutting `sheet` in a copy: the copy, its
/// record order, the connected region of each record face (named by the region's lowest
/// face), and the copy's tolerance. Faces are in one region when they meet at an edge the
/// imprint did not make: the regions are delimited by the edges it made (those that carry no
/// tag of `body`'s own edges, [`history::untagged_edges`]) and by its common edges, which may
/// be edges of `body` the cutter runs along. Original face joins remain traversable unless the
/// cutter meets them. `body` may be a closed sheet ([`is_sheets_open_or_closed`]). With `closed`,
/// it may also be a closed manifold body that holds material (a closed sheet a caller keeps as
/// one), whose regions are cut the same way. `cutter` says what `sheet` must be: one or more
/// sheets, open or closed, or a closed manifold solid, whose faces cut as a sheet's do. Both
/// operands are unchanged.
///
/// Where the cutter crosses an edge twice so close by that one vertex could hold both crossings,
/// the cut is made with a vertex for each and with one for both, and the valid one is taken; of
/// two valid ones that whose widest vertex is narrower, the nearer to the exact crossings
/// (#39190). Either way can be the poor one: one vertex for both can be too wide for the body's
/// check, and two so near can grow into one that swallows the piece of the edge between them.
/// Where neither is valid, the cut with a vertex for each is given as doubtful
/// ([`SheetRegions::doubtful`]): what a caller keeps of it can still be.
///
/// # Errors
/// [`Error::Argument`] for the same operand twice, a `body` that is not one or more sheets
/// (nor, with `closed`, a closed manifold body), or a `sheet` that is not what `cutter` says;
/// [`Error::CurveDoesNotCut`] when no common edge separates two regions; the kernel's errors.
fn sheet_regions(
    name: &'static str,
    body: &Body,
    sheet: &Body,
    closed: bool,
    cutter: Cutter,
) -> Result<SheetRegions> {
    let grazes = Grazes::default();
    let apart = holding_grazes(grazes.clone(), || {
        sheet_regions_once(name, body, sheet, closed, cutter)
    });
    if !grazes.kept_apart() || stopped(&apart) {
        return apart;
    }
    let shared = holding_grazes(Grazes::shared(), || {
        sheet_regions_once(name, body, sheet, closed, cutter)
    });
    if stopped(&shared) {
        return shared;
    }
    match (widest_if_valid(&apart)?, widest_if_valid(&shared)?) {
        (Some(a), Some(s)) if s < a => shared,
        (None, Some(_)) => shared,
        (Some(_), _) => apart,
        (None, None) => {
            let mut cut = apart?;
            // (a sheet that fails the check itself says nothing about its cut)
            cut.doubtful = body.check(CheckLevel::All)?.is_valid();
            Ok(cut)
        }
    }
}

/// Why a piece of a cut that fails the body's check either way is refused ([`sound`]).
const GRAZED_EDGE: &str =
    "the cutting surface only just crosses an edge of the sheet, and the cut \
     there does not pass the body check: move the surface or the edge a little further apart";

/// Whether a cut was stopped by the caller, not refused.
fn stopped(regions: &Result<SheetRegions>) -> bool {
    matches!(regions, Err(Error::Cancelled | Error::OutOfFuel { .. }))
}

/// The tolerance of the widest vertex of a cut that passes the body's check, `None` for any
/// other and for a refusal.
///
/// # Errors
/// The check's errors.
fn widest_if_valid(regions: &Result<SheetRegions>) -> Result<Option<f64>> {
    let Ok(SheetRegions { cut, .. }) = regions else {
        return Ok(None);
    };
    if !cut.check(CheckLevel::All)?.is_valid() {
        return Ok(None);
    }
    let vertices = cut.to_record()?.0.vertices;
    Ok(Some(
        vertices.iter().map(|v| v.tolerance).fold(0.0, f64::max),
    ))
}

/// [`sheet_regions`]' cut.
struct SheetRegions {
    /// The copy of the sheet, cut.
    cut: Body,
    /// Its record order.
    order: Order,
    /// The region of each of its record faces.
    region: Vec<usize>,
    /// The cut copy's tolerance.
    tolerance: f64,
    /// Whether it fails the body's check, which the sheet passes, so that what is kept of it is
    /// to be checked.
    doubtful: bool,
}

/// [`sheet_regions`] made one way, as this thread's calls hold two crossings of an edge that are
/// nearly one ([`Grazes`]).
fn sheet_regions_once(
    name: &'static str,
    body: &Body,
    sheet: &Body,
    closed: bool,
    cutter: Cutter,
) -> Result<SheetRegions> {
    if std::ptr::eq(body, sheet) {
        return Err(Error::Argument);
    }
    let (cut, common, tolerance) = run_on(name, &[("brep", body), ("sheet", sheet)], |k| {
        let mut a = {
            let b = body.lock();
            if !(is_sheets_open_or_closed(k, &b)? || (closed && is_manifold_solid(&b)?)) {
                return Ok(Err(Error::Argument));
            }
            brep_copy(k, &b)?
        };
        let mut t = {
            let b = sheet.lock();
            let fits = match cutter {
                Cutter::Sheets => is_sheets_open_or_closed(k, &b)?,
                Cutter::Solid => is_manifold_solid(&b)?,
            };
            if !fits {
                return Ok(Err(Error::Argument));
            }
            brep_copy(k, &b)?
        };
        matched_tolerances(k, &mut a, &mut t)?;
        if let Err(error) = history::tag_edges(&mut a) {
            return Ok(Err(error));
        }
        let intersection = boolean_with_curves(k, a, t, BooleanOperation::Imprint)?;
        let mut cut = match finish(k, intersection.outcome.result, Expect::FACES)? {
            Ok(cut) => cut,
            Err(error) => return Ok(Err(error)),
        };
        // The boolean's common edges are those it matched with an edge of `sheet`. Where the
        // cut grazes an edge of `body`, a cut edge can end at another vertex than its partner
        // on `sheet` and stay unmatched (#39190): the edges the imprint made are cuts too.
        let mut cuts = intersection.intersection_edges;
        cuts.extend(history::untagged_edges(&cut));
        if let Err(error) = history::clear(&mut cut) {
            return Ok(Err(error));
        }
        let tolerance = cut.tolerance();
        Ok(Ok((cut, cuts, tolerance)))
    })??;
    let common: HashSet<_> = common.into_iter().collect();
    let cut = Body::new(cut);
    let (record, order) = cut.to_record()?;
    let mut region: Vec<usize> = (0..record.faces.len()).collect();
    for (edge, id) in record.edges.iter().zip(&order.edges) {
        if common.contains(id) {
            continue;
        }
        let Some(first) = edge.uses.first() else {
            continue;
        };
        for other in edge.uses.iter().skip(1) {
            let a = root(&mut region, first.face as usize);
            let b = root(&mut region, other.face as usize);
            *region.get_mut(a.max(b)).ok_or(Error::Exception)? = a.min(b);
        }
    }
    let region: Vec<usize> = (0..region.len()).map(|i| root(&mut region, i)).collect();
    let mut separated = false;
    for (edge, id) in record.edges.iter().zip(&order.edges) {
        if !common.contains(id) {
            continue;
        }
        if let Some(first) = edge.uses.first() {
            let first = region.get(first.face as usize).ok_or(Error::Exception)?;
            separated |= edge
                .uses
                .iter()
                .skip(1)
                .any(|u| region.get(u.face as usize) != Some(first));
        }
    }
    if !separated {
        return Err(Error::CurveDoesNotCut);
    }
    Ok(SheetRegions {
        cut,
        order,
        region,
        tolerance,
        doubtful: false,
    })
}

/// A copy of sheet `body` trimmed by the complete bounded cutting `sheet`, retaining the
/// connected regions nearest `points`. Intersections are the boolean's common edges, not
/// extended face surfaces; original face joins remain traversable unless the cutter meets
/// them ([`sheet_regions`]). Picks use distances to exact trimmed faces, with the body's own
/// tolerance deciding an ambiguous pick on the cut. Either may be a closed sheet (a closed
/// body with nothing inside), which a trim opens. Both operands and their provenance are
/// preserved.
///
/// # Errors
/// [`Error::Argument`] for an empty or excessive pick list, nonfinite coordinates, the same
/// operand twice, or an operand that is not one or more sheets; [`Error::CurveDoesNotCut`] when the
/// intersection does not separate the target; [`Error::Unsupported`] for an ambiguous pick,
/// and for what is kept failing the body's check beside an edge the cutter only just crosses;
/// the kernel's errors.
pub fn trim_sheet(body: &Body, sheet: &Body, points: &[[f64; 3]]) -> Result<Body> {
    region_picks_ok(points)?;
    let regions = sheet_regions("trim_sheet", body, sheet, false, Cutter::Sheets)?;
    let SheetRegions {
        cut,
        order,
        region,
        tolerance,
        doubtful,
    } = regions;
    let kept = picked_regions(&cut, &order, &region, tolerance, points)?;
    regions_kept(cut, &order, &region, &kept, doubtful)
}

/// A copy of sheet `body` cut where the boundary of the closed `solid` meets it (its faces as
/// they are, never extended, as [`trim_sheet`]'s cutting sheet cuts), keeping what `keep`
/// says: every region on the side of the solid a point is on ([`SolidKeep::Side`]: inside its
/// material, or outside it), or the regions nearest points, as [`trim_sheet`] picks them.
///
/// A region's side is the kernel's classification against `solid` of an interior point of
/// each of its faces ([`Body::face_internal_points`], [`Body::classify_points`], one call for
/// all of them). Points on the solid's boundary say nothing; the region's other faces decide.
/// Every region is cut off from the others wherever the solid's boundary crosses the sheet, so
/// its faces agree: faces that disagree are refused rather than kept on one side. `body` may
/// also be one closed manifold shell (a sheet that closes on itself), cut as [`split_sheet`]
/// cuts one. Both operands and their provenance are preserved.
///
/// # Errors
/// - [`Error::Argument`]: no point, more than [`MAX_REGION_PICKS`], a coordinate that is not
///   finite, the same operand twice, a `body` that is neither one or more sheets nor a closed
///   manifold shell, or a `solid` that is not a closed manifold solid;
/// - [`Error::CurveDoesNotCut`]: the solid's boundary separates no region of the sheet, or
///   (keeping a side) every region is on one side of it: the sheet lies wholly inside or
///   outside the solid, or only touches it;
/// - [`Error::Unsupported`]: a point picking a side on the solid's boundary
///   ([`SOLID_PICK_ON_THE_BOUNDARY`]), a region on the boundary ([`SHEET_ON_THE_SOLID_BOUNDARY`])
///   or on both sides ([`REGION_ON_BOTH_SIDES`]), or an ambiguous pick, as [`trim_sheet`];
/// - the kernel's errors (a point in a region it is unsure is material: [`Error::UnsureRegion`]).
pub fn trim_sheet_by_solid(body: &Body, solid: &Body, keep: SolidKeep<'_>) -> Result<Body> {
    region_picks_ok(keep.points())?;
    if std::ptr::eq(body, solid) {
        return Err(Error::Argument);
    }
    // One copy cuts and tells the sides, so an edit of `solid` meanwhile can't part the two.
    let solid = &solid.copy()?;
    // The operands are checked here, before a point is classified: against a cutter that is no
    // solid a side would mean nothing.
    let regions = sheet_regions("trim_sheet_by_solid", body, solid, true, Cutter::Solid)?;
    let SheetRegions {
        cut,
        order,
        region,
        tolerance,
        doubtful,
    } = regions;
    let kept = match keep {
        SolidKeep::Side(p) => {
            let want = solid.classify_point(p)?;
            if want == PointClass::OnBoundary {
                return Err(Error::Unsupported(SOLID_PICK_ON_THE_BOUNDARY));
            }
            let sides = region_sides(&cut, &order, &region, solid)?;
            let kept: Vec<usize> = sides
                .iter()
                .filter(|(_, side)| *side == want)
                .map(|(r, _)| *r)
                .collect();
            // Every region on one side, this one or the other: the solid only touches the sheet.
            if kept.is_empty() || kept.len() == sides.len() {
                return Err(Error::CurveDoesNotCut);
            }
            kept
        }
        SolidKeep::Regions(points) => picked_regions(&cut, &order, &region, tolerance, points)?,
    };
    regions_kept(cut, &order, &region, &kept, doubtful)
}

/// Points [`trim_sheet`] may pick regions with: at least one, at most [`MAX_REGION_PICKS`],
/// every coordinate finite.
///
/// # Errors
/// [`Error::Argument`] where they are not.
fn region_picks_ok(points: &[[f64; 3]]) -> Result<()> {
    if points.is_empty()
        || points.len() > MAX_REGION_PICKS
        || points.iter().flatten().any(|x| !x.is_finite())
    {
        return Err(Error::Argument);
    }
    Ok(())
}

/// The region of `cut` (its record order `order`, `region` each record face's region) each of
/// `points` picks: the region of the trimmed face nearest it, refused where the two nearest
/// regions are as near within `tolerance`.
///
/// # Errors
/// [`Error::Unsupported`] for an ambiguous pick ([`SHEET_PICK_ON_A_CUT`]) or a face whose
/// distance the kernel does not answer; the kernel's errors.
fn picked_regions(
    cut: &Body,
    order: &Order,
    region: &[usize],
    tolerance: f64,
    points: &[[f64; 3]],
) -> Result<Vec<usize>> {
    // Each region's nearest face decides its distance. Two faces in the same region do not
    // make a pick ambiguous (a point can lie on an original face join). Only the two nearest
    // distinct regions matter. The second nearest distance never increases, so a discarded
    // region's previous faces cannot enter a later nearest pair. A nearer face of that region
    // is considered when it is visited, so discarding the previous minimum loses no candidate.
    // Thus storage is bounded by the picks, not the product of picks and regions.
    let mut distances: Vec<Vec<(usize, f64)>> = points.iter().map(|_| Vec::new()).collect();
    for (face, &r) in region.iter().enumerate() {
        for (row, distance) in distances
            .iter_mut()
            .zip(cut.face_distances(order, face, points)?)
        {
            let distance = distance.ok_or(Error::Unsupported(
                "a trim region has no exact nearest point",
            ))?;
            if !distance.is_finite() {
                return Err(Error::Unsupported("a trim region's distance is not finite"));
            }
            if let Some((_, previous)) = row.iter_mut().find(|(id, _)| *id == r) {
                *previous = previous.min(distance);
            } else {
                row.push((r, distance));
            }
            row.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            row.truncate(2);
        }
    }
    let mut kept = Vec::new();
    for row in distances {
        let &(r, nearest) = row.first().ok_or(Error::Argument)?;
        if row
            .get(1)
            .is_some_and(|(_, second)| are_same_to_tol(*second, nearest, tolerance))
        {
            return Err(Error::Unsupported(SHEET_PICK_ON_A_CUT));
        }
        kept.push(r);
    }
    Ok(kept)
}

/// Each region of `cut` (its record order `order`, `region` each record face's region) with its
/// side of `solid`, [`PointClass::Inside`] or [`PointClass::Outside`], in the order of the
/// regions' lowest faces: the kernel's classification of an interior point of each face, one
/// call for them all. A face whose point is on the solid's boundary says nothing.
///
/// # Errors
/// [`Error::Unsupported`]: a region whose every point is on the boundary
/// ([`SHEET_ON_THE_SOLID_BOUNDARY`]) or whose faces disagree ([`REGION_ON_BOTH_SIDES`]); the
/// kernel's errors, a point's own included.
fn region_sides(
    cut: &Body,
    order: &Order,
    region: &[usize],
    solid: &Body,
) -> Result<Vec<(usize, PointClass)>> {
    let inside = cut.face_internal_points(order)?;
    if inside.len() != region.len() {
        return Err(Error::Exception);
    }
    let classes = solid.classify_points(&inside)?;
    if classes.len() != region.len() {
        return Err(Error::Exception);
    }
    // Each region's side so far, `None` while only boundary points were read.
    let mut sides: BTreeMap<usize, Option<PointClass>> = BTreeMap::new();
    for (&r, class) in region.iter().zip(classes) {
        let side = sides.entry(r).or_insert(None);
        match (class?, *side) {
            (PointClass::OnBoundary, _) => {}
            (class, None) => *side = Some(class),
            (class, Some(was)) if class == was => {}
            (_, Some(_)) => return Err(Error::Unsupported(REGION_ON_BOTH_SIDES)),
        }
    }
    sides
        .into_iter()
        .map(|(r, side)| {
            side.map(|s| (r, s))
                .ok_or(Error::Unsupported(SHEET_ON_THE_SOLID_BOUNDARY))
        })
        .collect()
}

/// `cut` (its record order `order`, `region` each record face's region) without the faces of
/// the regions not in `kept`: `cut` itself where every region is kept. What is kept of a
/// `doubtful` cut is to pass the body's check ([`sound`]).
///
/// # Errors
/// Those of [`remove_faces`] and [`sound`].
fn regions_kept(
    cut: Body,
    order: &Order,
    region: &[usize],
    kept: &[usize],
    doubtful: bool,
) -> Result<Body> {
    let dropped: Vec<usize> = region
        .iter()
        .enumerate()
        .filter_map(|(f, r)| (!kept.contains(r)).then_some(f))
        .collect();
    let kept = if dropped.is_empty() {
        cut
    } else {
        remove_faces(&cut, order, &dropped)?
    };
    sound(kept, doubtful)
}

/// `piece`, kept of a cut that passes the body's check, or of a `doubtful` one
/// ([`SheetRegions::doubtful`]), which is to pass that check itself.
///
/// # Errors
/// [`Error::Unsupported`] for a piece of a doubtful cut that does not pass; the check's errors.
fn sound(piece: Body, doubtful: bool) -> Result<Body> {
    if doubtful && !piece.check(CheckLevel::All)?.is_valid() {
        return Err(Error::Unsupported(GRAZED_EDGE));
    }
    Ok(piece)
}

/// Sheet `body` split by the complete bounded cutting `sheet` into its connected regions, each
/// region a copy of `body` cut where `sheet` meets it, with the faces of every other region
/// taken away. The regions are those [`trim_sheet`] picks from (the boolean's common edges
/// delimit them; the cutter's faces are never extended), in the order of their lowest record
/// face in the cut copy. Every face of the cut copy is in exactly one region, so the regions
/// together are the whole of `body`. `body` may also be closed (a closed sheet: a full turn of
/// a surface), whose regions are then open sheets. Both operands and their provenance are
/// preserved.
///
/// # Errors
/// [`Error::Argument`] for the same operand twice, a `sheet` that is not one or more sheets, or
/// a `body` that is neither that nor a closed manifold body;
/// [`Error::CurveDoesNotCut`] when the intersection does not separate the target;
/// [`Error::Unsupported`] for a region that fails the body's check beside an edge the cutter only
/// just crosses; the kernel's errors.
pub fn split_sheet(body: &Body, sheet: &Body) -> Result<Vec<Body>> {
    let SheetRegions {
        cut,
        order,
        region,
        doubtful,
        ..
    } = sheet_regions("split_sheet", body, sheet, true, Cutter::Sheets)?;
    let mut roots: Vec<usize> = region.clone();
    roots.sort_unstable();
    roots.dedup();
    roots
        .iter()
        .map(|r| {
            let others: Vec<usize> = region
                .iter()
                .enumerate()
                .filter_map(|(f, x)| (x != r).then_some(f))
                .collect();
            sound(remove_faces(&cut, &order, &others)?, doubtful)
        })
        .collect()
}

/// A body cut along dropped curves in a copy of it: the copy, the cut lines' edges and the
/// copy's tolerance.
type DroppedCut = (Brep, Vec<EdgeId>, f64);

/// A copy of `body` cut along `chains` dropped square onto its faces, without the regions no
/// point of `points` picks. A chain is a list of curves that meet end to end: a closed loop,
/// or an open run.
///
/// Every face is cut on its own, one chain at a time: the chain's curves are dropped onto the
/// face's surface over the face's parameter box (each point of a curve to its foot on the
/// surface, as [`crate::sweep::drop_curves`] drops them, within `tolerance`) and merged into
/// the face and into each piece earlier chains cut off it, where each run of them that closes,
/// on itself, on the face's boundary or on an earlier cut line, splits off a face. A chain that
/// bounds nothing on a face leaves that face as it was (the chain is tried again once another
/// chain has cut the face, in case it ends on that chain's line). Faces that meet at an edge
/// that is not a cut line are in one region; each point picks the region of the face nearest it
/// (the kernel's distance to the face as it is trimmed), and the faces of the other regions are
/// taken out, with the edges and vertices only they used. `body` is unchanged.
///
/// # Errors
/// - [`Error::Argument`]: no chain, an empty chain, more than [`MAX_CURVES`] curves in all, a
///   curve refused, a tolerance not finite or outside `[1e-9, 1e3)`, no point, more than
///   [`MAX_PICKS`], or a coordinate that is not finite;
/// - [`Error::CurveDoesNotCut`]: a chain bounds no region on any face (an open run that ends
///   inside a face, or a chain whose drop lies off the faces as they are trimmed);
/// - [`Error::Unsupported`], with the reason: a curve the kernel drops onto no face (one beside
///   the body, or one across the seam of a closed face, which the kernel's drop does not follow
///   round), a point as near one region as another (on a cut line), or one whose distance to a
///   face the kernel does not answer;
/// - the kernel's errors, and those of [`Body::to_record`] and [`remove_faces`].
pub fn trim_by_dropped_curves(
    body: &Body,
    chains: &[Vec<Curve>],
    points: &[[f64; 3]],
    tolerance: f64,
) -> Result<Body> {
    let curves = chains
        .iter()
        .map(Vec::len)
        .fold(0usize, usize::saturating_add);
    if chains.is_empty()
        || chains.iter().any(Vec::is_empty)
        || curves > MAX_CURVES
        || !tolerance_ok(tolerance)
        || points.is_empty()
        || points.len() > MAX_PICKS
        || points.iter().flatten().any(|x| !x.is_finite())
    {
        return Err(Error::Argument);
    }
    let (cut, lines, pick_tolerance) = run_on("trim_by_dropped_curves", &[("brep", body)], |k| {
        cut_dropped(k, body, chains, tolerance)
    })??;
    let lines: HashSet<EdgeId> = lines.into_iter().collect();
    keep_picked(Body::new(cut), &lines, points, pick_tolerance)
}

/// [`trim_by_dropped_curves`]'s cut ([`DroppedCut`]): every face of a copy of `body` cut along
/// each chain dropped onto it, a face (or a piece of one) a chain bounds nothing on put back as
/// it was. The copy's own edges are tagged first ([`history::tag_edges`]); the cut lines are
/// the edges without the tag once every chain is merged, and the tags are then removed.
fn cut_dropped(
    k: &mut Kernel,
    body: &Body,
    chains: &[Vec<Curve>],
    tolerance: f64,
) -> solidcore::Result<Result<DroppedCut>> {
    let mut given = Vec::new();
    for chain in chains {
        match kernel_curves(k, chain) {
            Ok(c) => given.push(c),
            Err(e) => return Ok(Err(e)),
        }
    }
    let mut a = {
        let g = body.lock();
        brep_copy(k, &g)?
    };
    if let Err(e) = history::tag_edges(&mut a) {
        return Ok(Err(e));
    }
    // the copy's faces as they are before any cut
    let faces: Vec<FaceId> = a.face_list().to_vec();
    // whether each curve of each chain has landed on a face's parameter box, and whether each
    // chain has cut a face
    let mut landed: Vec<Vec<bool>> = given.iter().map(|chain| vec![false; chain.len()]).collect();
    let mut cuts = vec![false; given.len()];
    for f in faces {
        // every chain's drop onto the face, before a cut changes the face
        let mut drops = Vec::new();
        for (chain, seen) in given.iter().zip(&mut landed) {
            let pieces = match dropped_on(k, &a, f, chain, tolerance)? {
                Ok(pieces) => pieces,
                Err(e) => return Ok(Err(e)),
            };
            for (seen, of_curve) in seen.iter_mut().zip(&pieces) {
                *seen |= !of_curve.is_empty();
            }
            drops.push(pieces.into_iter().flatten().collect::<Vec<KCurve>>());
        }
        // the face and the pieces cut off it so far; the chains still to cut it
        let mut pieces = vec![f];
        let mut waiting: Vec<usize> = (0..drops.len())
            .filter(|&c| drops.get(c).is_some_and(|d| !d.is_empty()))
            .collect();
        // A chain that ends on another chain's line cuts only after that chain: the chains
        // that cut nothing are tried again while a pass still cuts with one of them.
        loop {
            let mut left = Vec::new();
            for &c in &waiting {
                let Some(dropped) = drops.get(c) else {
                    return Ok(Err(Error::Exception));
                };
                let mut cut_here = false;
                for g in pieces.clone() {
                    let merged = a.with_rollback(
                        |a| merge_on(k, a, g, dropped, tolerance),
                        |r| matches!(r, Ok(Ok(_))),
                    )?;
                    match merged {
                        Ok((made, _)) => {
                            pieces.extend(made);
                            cut_here = true;
                        }
                        Err(Error::CurveDoesNotCut) => {}
                        Err(e) => return Ok(Err(e)),
                    }
                }
                if cut_here {
                    if let Some(cut) = cuts.get_mut(c) {
                        *cut = true;
                    }
                } else {
                    left.push(c);
                }
            }
            let progress = left.len() < waiting.len();
            waiting = left;
            if !progress || waiting.is_empty() {
                break;
            }
        }
    }
    // A curve the kernel drops onto no face is no part of any cut.
    if landed.iter().flatten().any(|seen| !seen) {
        return Ok(Err(Error::Unsupported(CURVE_LANDS_NOWHERE)));
    }
    // A chain that lands but bounds nothing anywhere: the cut asked for is not the one made.
    if cuts.contains(&false) {
        return Ok(Err(Error::CurveDoesNotCut));
    }
    let lines = history::untagged_edges(&a);
    if let Err(e) = history::clear(&mut a) {
        return Ok(Err(e));
    }
    let tol = a.tolerance();
    Ok(Ok((a, lines, tol)))
}

/// A copy of `body` with each face cut along its own `chains` (the face, by its place in the
/// body's list of faces, and curves on it that meet end to end), without the regions no point of
/// `points` picks: [`trim_by_dropped_curves`] for lines each made for one face, which a face bent
/// back over another would otherwise be cut by too.
///
/// Each chain cuts every piece of its face it can: one that ends on another chain's line in some
/// piece is tried again there once that line is cut in. A chain, or a part of one, that bounds
/// nothing in the end is left out: whether what is kept is bounded as it should be is for the
/// caller to check.
///
/// # Errors
/// As [`trim_by_dropped_curves`], with [`Error::Argument`] too for a face past the body's, and
/// [`Error::CurveDoesNotCut`] only where no chain bounds a region.
pub fn trim_faces_by_curves(
    body: &Body,
    chains: &[(usize, Vec<Curve>)],
    points: &[[f64; 3]],
    tolerance: f64,
) -> Result<Body> {
    let curves = chains
        .iter()
        .map(|(_, c)| c.len())
        .fold(0usize, usize::saturating_add);
    if chains.is_empty()
        || chains.iter().any(|(_, c)| c.is_empty())
        || curves > MAX_CURVES
        || !tolerance_ok(tolerance)
        || points.is_empty()
        || points.len() > MAX_PICKS
        || points.iter().flatten().any(|x| !x.is_finite())
    {
        return Err(Error::Argument);
    }
    let (cut, lines, pick_tolerance) = run_on("trim_faces_by_curves", &[("brep", body)], |k| {
        cut_faces(k, body, chains, tolerance)
    })??;
    let lines: HashSet<EdgeId> = lines.into_iter().collect();
    keep_picked(Body::new(cut), &lines, points, pick_tolerance)
}

/// [`trim_faces_by_curves`]'s cut ([`DroppedCut`]), its lines found as [`cut_dropped`]'s are.
fn cut_faces(
    k: &mut Kernel,
    body: &Body,
    chains: &[(usize, Vec<Curve>)],
    tolerance: f64,
) -> solidcore::Result<Result<DroppedCut>> {
    let mut a = {
        let g = body.lock();
        brep_copy(k, &g)?
    };
    if let Err(e) = history::tag_edges(&mut a) {
        return Ok(Err(e));
    }
    let faces: Vec<FaceId> = a.face_list().to_vec();
    // each face's chains, dropped onto it before a cut changes it
    let mut drops: BTreeMap<usize, Vec<Vec<KCurve>>> = BTreeMap::new();
    for (at, chain) in chains {
        let Some(&f) = faces.get(*at) else {
            return Ok(Err(Error::Argument));
        };
        let given = match kernel_curves(k, chain) {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let landed: Vec<KCurve> = match dropped_on(k, &a, f, &given, tolerance)? {
            Ok(pieces) => pieces.into_iter().flatten().collect(),
            Err(e) => return Ok(Err(e)),
        };
        if !landed.is_empty() {
            drops.entry(*at).or_default().push(landed);
        }
    }
    let mut any = false;
    for (at, chains) in &drops {
        let Some(&f) = faces.get(*at) else {
            return Ok(Err(Error::Argument));
        };
        // the face and the pieces cut off it so far, each with the chains still to cut it
        let mut pieces = vec![(f, (0..chains.len()).collect::<Vec<usize>>())];
        let mut progress = true;
        while progress {
            progress = false;
            for (c, chain) in chains.iter().enumerate() {
                let mut i = 0;
                while let Some((g, waiting)) = pieces.get(i).cloned() {
                    i += 1;
                    if !waiting.contains(&c) {
                        continue;
                    }
                    let merged = a.with_rollback(
                        |a| merge_on(k, a, g, chain, tolerance),
                        |r| matches!(r, Ok(Ok(_))),
                    )?;
                    let made = match merged {
                        Ok((made, _)) => made,
                        Err(Error::CurveDoesNotCut) => continue,
                        Err(e) => return Ok(Err(e)),
                    };
                    // no piece has this chain to cut it still
                    let rest: Vec<usize> = waiting.into_iter().filter(|&w| w != c).collect();
                    if let Some(slot) = pieces.get_mut(i - 1) {
                        slot.1.clone_from(&rest);
                    }
                    pieces.extend(made.into_iter().map(|m| (m, rest.clone())));
                    (progress, any) = (true, true);
                }
            }
        }
    }
    if !any {
        return Ok(Err(Error::CurveDoesNotCut));
    }
    let lines = history::untagged_edges(&a);
    if let Err(e) = history::clear(&mut a) {
        return Ok(Err(e));
    }
    let tol = a.tolerance();
    Ok(Ok((a, lines, tol)))
}

/// The region of record face `i`: the least face it is joined to (`joined` holds, for each
/// face, itself or a lesser face of its region).
fn region_of(joined: &[usize], mut i: usize) -> usize {
    while let Some(&j) = joined.get(i) {
        if j >= i {
            break;
        }
        i = j;
    }
    i
}

/// A copy of `cut` without the regions no point of `points` picks. Faces that meet at an edge
/// not in `lines` (the cut lines) are in one region; a point picks the region of the face
/// nearest it. A point whose two nearest regions are the same distance away within `tolerance`
/// picks neither: refused.
fn keep_picked(
    cut: Body,
    lines: &HashSet<EdgeId>,
    points: &[[f64; 3]],
    tolerance: f64,
) -> Result<Body> {
    let (record, order) = cut.to_record()?;
    let mut joined: Vec<usize> = (0..record.faces.len()).collect();
    for (e, id) in record.edges.iter().zip(&order.edges) {
        if lines.contains(id) {
            continue;
        }
        let mut uses = e.uses.iter().map(|u| u.face as usize);
        let Some(first) = uses.next() else {
            continue;
        };
        for other in uses {
            let (a, b) = (region_of(&joined, first), region_of(&joined, other));
            if let Some(slot) = joined.get_mut(a.max(b)) {
                *slot = a.min(b);
            }
        }
    }
    let regions: Vec<usize> = (0..joined.len()).map(|i| region_of(&joined, i)).collect();
    // for each point, its distance to each region: that of the region's nearest face
    let mut nearest: Vec<BTreeMap<usize, f64>> = points.iter().map(|_| BTreeMap::new()).collect();
    for (face, &region) in regions.iter().enumerate() {
        let distances = cut.face_distances(&order, face, points)?;
        for (row, d) in nearest.iter_mut().zip(distances) {
            let Some(d) = d.filter(|d| d.is_finite()) else {
                return Err(Error::Unsupported(
                    "the distance from a point to keep to a face of the cut body has no answer",
                ));
            };
            let least = row.entry(region).or_insert(d);
            if d < *least {
                *least = d;
            }
        }
    }
    let mut kept = HashSet::new();
    for row in &nearest {
        let mut by_distance: Vec<(f64, usize)> = row.iter().map(|(r, d)| (*d, *r)).collect();
        by_distance.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(&(least, region)) = by_distance.first() else {
            return Err(Error::Exception);
        };
        if by_distance
            .get(1)
            .is_some_and(|(next, _)| are_same_to_tol(*next, least, tolerance))
        {
            return Err(Error::Unsupported(PICK_ON_A_CUT));
        }
        kept.insert(region);
    }
    let dropped: Vec<usize> = regions
        .iter()
        .enumerate()
        .filter_map(|(face, region)| (!kept.contains(region)).then_some(face))
        .collect();
    if dropped.is_empty() {
        // every region is picked: the cut body as it is
        return Ok(cut);
    }
    remove_faces(&cut, &order, &dropped)
}

/// Remove a connected feature whose two boundary loops need extensions that cross.
/// The returned solid and its history belong to a copy. `None` means the selection
/// did not use a patch trimmed at the intersection of its two extensions.
///
/// # Errors
/// Invalid face indices, a refused extension or a result that is not a closed solid.
pub fn remove_feature_with_crossing_patches(
    body: &Body,
    order: &Order,
    faces: &[usize],
) -> Result<Option<(Body, History)>> {
    remove_extended_feature(body, order, faces, Boundary::CrossingPair, None)
}

/// Remove a connected group of faces bounded by a single loop by extending their
/// neighbours, each on its own surface (plane, cylinder, B-spline...), into that loop and
/// trimming them where they meet: a straight round with its rolling-ball end caps, or a
/// flat top beside a groove whose wall and curved side extend to meet. The extended
/// neighbours are joined back to the faces they came from. Return `None` when the
/// selection is disconnected or the loop cannot be closed.
///
/// # Errors
/// As [`remove_feature_with_crossing_patches`].
pub fn remove_extending_neighbours(
    body: &Body,
    order: &Order,
    faces: &[usize],
) -> Result<Option<(Body, History)>> {
    remove_extended_feature(body, order, faces, Boundary::OneLoop, None)
}

/// [`remove_extending_neighbours`] with the neighbours extended by `distance` (mm) instead of
/// the automatic twice the loop's box size. A long loop around a small corner (a long round
/// ending in a tangent chain) extends its neighbours far past where they meet, where a
/// curved one can cross the others again and leave the patch open; a distance near the
/// corner's size closes it.
///
/// # Errors
/// [`Error::Argument`] for a distance not finite and positive; as
/// [`remove_extending_neighbours`] otherwise.
pub fn remove_extending_neighbours_by(
    body: &Body,
    order: &Order,
    faces: &[usize],
    distance: f64,
) -> Result<Option<(Body, History)>> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(Error::Argument);
    }
    remove_extended_feature(body, order, faces, Boundary::OneLoop, Some(distance))
}

/// [`remove_extending_neighbours`] (or [`remove_extending_neighbours_by`] with a `distance`)
/// where a neighbour that runs a picked round on past one of its ends is capped across that
/// end instead of extended ([`crate::round_end::round_end_caps`]): the round taken from the
/// middle of a tangent chain of rounds, the next round running smoothly on from it into the
/// gap. `None` without such a neighbour, as where the loop does not close.
///
/// # Errors
/// As [`remove_extending_neighbours_by`].
pub fn remove_extending_neighbours_capping_round_ends(
    body: &Body,
    order: &Order,
    faces: &[usize],
    distance: Option<f64>,
) -> Result<Option<(Body, History)>> {
    if distance.is_some_and(|d| !(d.is_finite() && d > 0.0)) {
        return Err(Error::Argument);
    }
    if faces.is_empty() || faces.len() > MAX_FACES {
        return Err(Error::Argument);
    }
    let caps = crate::round_end::round_end_caps(body, order, faces)?;
    if caps.is_empty() {
        return Ok(None);
    }
    remove_extended_feature_capped(body, order, faces, Boundary::OneLoop, distance, &caps)
}

/// One try of [`remove_extending_neighbours_retrying`], by its place in their order: the healed
/// body and its history, or `None` where that try does not close the loop.
pub type ExtensionTry<'a> = dyn Fn(&usize) -> Option<(Body, History)> + Sync + 'a;

/// [`remove_extending_neighbours`], and where solidcore's own distance leaves the patch open
/// (a long round's loop extends a curved neighbour round past where it meets the others),
/// [`remove_extending_neighbours_by`] a quarter, a sixteenth and a sixty-fourth of the body's
/// size (the diagonal of its exact box). Where none closes it, the same again with
/// [`remove_extending_neighbours_capping_round_ends`]: a neighbour that runs a picked round on
/// past its end (the next round of a tangent chain, whose extension only touches the others)
/// is capped across that end, so the round's sharp edge stops there in a flat face; a capped
/// try that fails is followed by a shorter one, one that does not close ends the search. `None`
/// where no try closes the loop; a try that fails is passed over like one that does not close.
/// Faces in several pieces, not joined across edges, have no try made for them.
///
/// The four tries without caps share nothing (each edits a copy of `body`), so `first` makes
/// them: given their places in that order and the try itself, it answers with what the first
/// place that closes the loop gives, made in turn (`places.iter().find_map(attempt)`) or beside
/// each other.
///
/// # Errors
/// [`Error::Cancelled`] when the work is cancelled; the error of the body's box or its faces.
pub fn remove_extending_neighbours_retrying(
    body: &Body,
    order: &Order,
    faces: &[usize],
    first: impl FnOnce(&[usize], &ExtensionTry<'_>) -> Option<(Body, History)>,
) -> Result<Option<(Body, History)>> {
    if !in_one_piece("remove_extending_neighbours_retrying", body, order, faces)? {
        return Ok(None);
    }
    let passed_over = |e: Error| match e {
        Error::Cancelled => Err(e),
        _ if crate::cancel::is_cancelled() => Err(Error::Cancelled),
        _ => Ok(()),
    };
    // (the box read once, by the first try that needs it)
    let shorter: std::sync::OnceLock<Result<[f64; 3]>> = std::sync::OnceLock::new();
    let shorter = || {
        shorter
            .get_or_init(|| {
                read_body("remove_extending_neighbours_retrying", body, |k, b| {
                    solidcore::blend::feature_executive::shorter_ext_dists(k, b)
                })
            })
            .clone()
    };
    let attempt = |&place: &usize| {
        let removed = match place.checked_sub(1) {
            None => remove_extending_neighbours(body, order, faces),
            Some(i) => match shorter() {
                Ok(distances) => {
                    let d = *distances.get(i)?;
                    remove_extending_neighbours_by(body, order, faces, d)
                }
                Err(_) => return None,
            },
        };
        removed.ok().flatten()
    };
    if let Some(removed) = first(&[0, 1, 2, 3], &attempt) {
        return Ok(Some(removed));
    }
    if crate::cancel::is_cancelled() {
        return Err(Error::Cancelled);
    }
    let shorter = shorter()?;
    for d in [None].into_iter().chain(shorter.map(Some)) {
        match remove_extending_neighbours_capping_round_ends(body, order, faces, d) {
            Ok(Some(removed)) => return Ok(Some(removed)),
            // no round end to cap, or capped it does not close: a shorter distance changes
            // neither
            Ok(None) => return Ok(None),
            Err(e) => passed_over(e)?,
        }
    }
    Ok(None)
}

/// Remove a connected ring of faces, the rounds all the way round a pocket's floor or a wall's
/// foot, between two loops that do not close alone: the neighbours along one loop (the walls)
/// and along the other (the floor) are extended, each on its own surface, and trimmed where they
/// meet. The distances are those of [`remove_extending_neighbours_retrying`], made by `first`
/// the same way. Where a wall runs on past a corner beside the ring (two rounds of a foot on a
/// curved floor end at other heights there), the faces along the ring are rebuilt whole, so that
/// it is cut back at the corner. `None` where the selection is no such ring or no distance closes
/// it; faces in several pieces, not joined across edges, are no ring.
///
/// # Errors
/// [`Error::Cancelled`] when the work is cancelled; the error of the body's box;
/// [`Error::Internal`] where a try failed so and no other closes the ring.
pub fn remove_ring_extending_neighbours(
    body: &Body,
    order: &Order,
    faces: &[usize],
    first: impl FnOnce(&[usize], &ExtensionTry<'_>) -> Option<(Body, History)>,
) -> Result<Option<(Body, History)>> {
    if !in_one_piece("remove_ring_extending_neighbours", body, order, faces)? {
        return Ok(None);
    }
    let shorter = read_body("remove_ring_extending_neighbours", body, |k, b| {
        solidcore::blend::feature_executive::shorter_ext_dists(k, b)
    })?;
    // the first internal failure of a try: a fault of ours, not a ring that does not close
    let internal: std::sync::OnceLock<Error> = std::sync::OnceLock::new();
    let attempt = |&place: &usize| {
        let distance = match place.checked_sub(1) {
            None => None,
            Some(i) => Some(*shorter.get(i)?),
        };
        match remove_extended_feature(body, order, faces, Boundary::Ring, distance) {
            Ok(removed) => removed,
            Err(e) => {
                if matches!(e, Error::Internal(_)) {
                    internal.get_or_init(|| e);
                }
                None
            }
        }
    };
    let removed = first(&[0, 1, 2, 3], &attempt);
    if removed.is_some() {
        return Ok(removed);
    }
    if crate::cancel::is_cancelled() {
        return Err(Error::Cancelled);
    }
    internal.into_inner().map_or(Ok(None), Err)
}

/// The neighbours of record faces `faces` of `body` (indices into `order`) that removing
/// them leaves with no area, not picked themselves, in face order: a band from a picked
/// chamfer's rail to where its other neighbour, run on over the chamfer's place, meets the
/// band's surface (a groove's side beside a plug joined back into a notch or a hole,
/// [`solidcore::blend::fillet_removal::ring::bands_left_without_area`]). They go with the
/// picked faces: no neighbour extended into the gap can close over them.
///
/// # Errors
/// [`Error::Argument`] for a face past `order`; the kernel's errors.
pub fn faces_left_without_area(body: &Body, order: &Order, faces: &[usize]) -> Result<Vec<usize>> {
    let picked = faces
        .iter()
        .map(|&i| order::face(order, i))
        .collect::<Result<Vec<_>>>()?;
    let found: Vec<FaceId> = read_body("faces_left_without_area", body, |k, b| {
        let mut found = Vec::new();
        for &f in &picked {
            let tol = solidcore::topology::face::p2::tolerance(b, f)?;
            for band in bands_left_without_area(k, b, f, tol)? {
                if !picked.contains(&band) && !found.contains(&band) {
                    found.push(band);
                }
            }
        }
        Ok(found)
    })?;
    let mut indices = found
        .iter()
        .map(|f| {
            order
                .faces
                .iter()
                .position(|g| g == f)
                .ok_or(Error::Exception)
        })
        .collect::<Result<Vec<_>>>()?;
    indices.sort_unstable();
    Ok(indices)
}

/// Remove `faces` and run each face they open on across its opening, on its own surface: a
/// hole's wall, each of its mouths closed by the faces it lies in. A straight line between two
/// of those faces that the hole cut in two goes on through the gap, also where the two only touch
/// along it (a round and the wall beside it), which no extension of them finds. `None` where that
/// does not close the solid. Unlike [`remove_extending_neighbours`] no neighbour grows past the
/// edges of the opening, so a selection whose neighbours must meet in a new edge is not closed.
/// Nor is a body of more than one solid: another one could lie in the opening, and would then lie
/// inside the closed one, its volume counted twice.
///
/// # Errors
/// [`Error::Argument`] for no face, too many or one twice; [`Error::Cancelled`] when the work is
/// cancelled; the errors of copying, of the edit and of the solid check.
pub fn remove_closing_openings(
    body: &Body,
    order: &Order,
    faces: &[usize],
) -> Result<Option<(Body, History)>> {
    if faces.is_empty() || faces.len() > MAX_FACES {
        return Err(Error::Argument);
    }
    if body.solid_count()? > 1 {
        return Ok(None);
    }
    let (result, mapped) = body.copy_with_order(order)?;
    let picked = crate::blend::each_once(&mapped.faces, faces)?;
    let mut closed = false;
    let history = history::recorded(&result, &mapped, Made::Plain, || {
        closed = with_body("remove_closing_openings", &result, |k, b| {
            close_openings(k, b, &picked)
        })?;
        Ok(())
    })?;
    if !closed {
        return Ok(None);
    }
    let (solid, proof) = run_taking("remove_closing_openings", &[("brep", &result)], |k| {
        finish_proved(k, result.take_held().0, Expect::SOLID)
    })??;
    Ok(Some((Body::held(solid, proof), history)))
}

/// What bounds the faces a removal takes out, and so how their neighbours close the gap.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Boundary {
    /// One loop, closed by the neighbours along it.
    OneLoop,
    /// Two loops, each closed by itself, whose patches cross and are trimmed there.
    CrossingPair,
    /// Two loops neither of which closes alone: the neighbours along one meet those along the
    /// other.
    Ring,
}

/// Whether record faces `faces` hang together across the edges they share. A removal closes one
/// feature, the faces the kernel reaches from the first across such edges, and does nothing for a
/// selection in several pieces ([`remove_extended_feature`]); this says so without a copy of the
/// body.
fn in_one_piece(call: &'static str, body: &Body, order: &Order, faces: &[usize]) -> Result<bool> {
    let picked = faces
        .iter()
        .map(|&i| order::face(order, i))
        .collect::<Result<Vec<_>>>()?;
    read_body(call, body, |_, b| {
        let mut apart: HashSet<FaceId> = picked.iter().copied().collect();
        let mut next: Vec<FaceId> = picked.first().copied().into_iter().collect();
        for f in &next {
            apart.remove(f);
        }
        while let Some(f) = next.pop() {
            for e in face_p4::edges(b, f, None, false, None)? {
                next.extend(
                    edge::faces(b, e, None)?
                        .into_iter()
                        .filter(|g| apart.remove(g)),
                );
            }
        }
        Ok(apart.is_empty())
    })
}

/// Whether face `f` lies between material and none.
fn bounds_material(b: &Brep, f: FaceId) -> solidcore::Result<bool> {
    Ok(!partition_face(b, f)? && !sheet_face(b, f)?)
}

fn remove_extended_feature(
    body: &Body,
    order: &Order,
    faces: &[usize],
    boundary: Boundary,
    distance: Option<f64>,
) -> Result<Option<(Body, History)>> {
    remove_extended_feature_capped(body, order, faces, boundary, distance, &[])
}

/// `caps` name faces of `body` itself; they are capped in its copy.
fn remove_extended_feature_capped(
    body: &Body,
    order: &Order,
    faces: &[usize],
    boundary: Boundary,
    distance: Option<f64>,
    caps: &[EndCap],
) -> Result<Option<(Body, History)>> {
    if faces.is_empty() || faces.len() > MAX_FACES {
        return Err(Error::Argument);
    }
    let (result, mapped) = body.copy_with_order(order)?;
    // the copy's face at the record index of each capped face
    let caps = caps
        .iter()
        .map(|c| {
            let i = order
                .faces
                .iter()
                .position(|&f| f == c.face)
                .ok_or(Error::Argument)?;
            Ok(EndCap {
                face: order::face(&mapped, i)?,
                ..*c
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let picked = faces
        .iter()
        .map(|&i| order::face(&mapped, i))
        .collect::<Result<Vec<_>>>()?;
    let selection: HashSet<_> = picked.iter().copied().collect();
    if selection.len() != picked.len() {
        return Err(Error::Argument);
    }
    let (operation, boundary_count) = match boundary {
        Boundary::OneLoop => ("remove_extending_neighbours", 1),
        Boundary::CrossingPair => ("remove_feature_with_crossing_patches", 2),
        Boundary::Ring => ("remove_ring_extending_neighbours", 2),
    };
    let mut trimmed = false;
    let history = history::recorded(&result, &mapped, Made::Plain, || {
        trimmed = with_body(operation, &result, |k, b| {
            // A cavity in what the ring took up would be left outside the solid: the faces that
            // bound material now still must once the ring is gone.
            let mut solid_faces = Vec::new();
            if boundary == Boundary::Ring && b.regions().len() > 2 {
                for &f in mapped.faces.iter().filter(|&f| !selection.contains(f)) {
                    if bounds_material(b, f)? {
                        solid_faces.push(f);
                    }
                }
            }
            let mut executive = FeatureExecutive::new(k, b)?;
            let Some(i) = executive.add_feature(
                k,
                &picked,
                RebuildBrepType::ExtendSurface,
                RebuildBrepType::FromOtherBrep,
            )?
            else {
                return Ok(false);
            };
            // add_feature starts at the first face. A second disconnected selection
            // must not be silently left behind.
            if !executive.features().get(i).is_some_and(|feature| {
                feature.loops.len() == boundary_count
                    && feature.faces.len() == selection.len()
                    && feature.faces.iter().all(|face| selection.contains(face))
            }) {
                return Ok(false);
            }
            if let Some(d) = distance {
                executive.set_base_ext_dist(d);
                executive.set_feature_ext_dist(d);
            }
            executive.set_end_caps(&caps);
            if boundary == Boundary::Ring && executive.ring_shrinks_a_neighbour(k)? {
                // (the rebuilt body's faces are new, so a cavity cannot be looked at again after)
                return Ok(solid_faces.is_empty() && executive.take_off_shrinking_ring(k)?);
            }
            if !executive.do_defeature(k)?.is_empty() {
                return Ok(false);
            }
            let (joined, crossed) = executive
                .features()
                .get(i)
                .map_or((false, false), |feature| {
                    (
                        feature.joined_patches,
                        feature.trimmed_crossing_base_patches,
                    )
                });
            drop(executive);
            match boundary {
                Boundary::OneLoop => {}
                Boundary::CrossingPair => return Ok(crossed),
                // each loop closed by itself is a feature between two faces, not a ring
                Boundary::Ring if !joined => return Ok(false),
                Boundary::Ring => {
                    for &f in &solid_faces {
                        if !bounds_material(b, f)? {
                            return Ok(false);
                        }
                    }
                    if crossed {
                        return Ok(true);
                    }
                }
            }
            // The extensions can leave their attachment edges as seams on the
            // original supports. Remove only joins between a patch and an old face.
            let original: HashSet<_> = mapped.faces.iter().copied().collect();
            let patches: Vec<_> = b
                .face_list()
                .iter()
                .copied()
                .filter(|face| !original.contains(face))
                .collect();
            solidcore::blend::feature_executive::remove_patch_rims(k, b, &mapped.faces, &patches)?;
            Ok(true)
        })?;
        Ok(())
    })?;
    if !trimmed {
        return Ok(None);
    }
    // Recording materializes UV trims. Check the solid the caller will receive.
    let (solid, proof) = run_taking("finish_crossing_patches", &[("brep", &result)], |k| {
        finish_proved(k, result.take_held().0, Expect::SOLID)
    })??;
    Ok(Some((Body::held(solid, proof), history)))
}

/// A copy of `body` without record faces `faces` (indices into `order`, distinct), and without
/// the edges and vertices only they used: what is left of a solid is a sheet. `body` is
/// unchanged.
///
/// # Errors
/// - [`Error::Argument`]: no face, more than [`MAX_FACES`], a face twice or past the record's
///   list or not the body's;
/// - [`Error::Empty`]: every face taken out;
/// - the kernel's errors.
pub fn remove_faces(body: &Body, order: &Order, faces: &[usize]) -> Result<Body> {
    validate_face_indices(order, faces)?;
    let picked = faces
        .iter()
        .map(|&i| order::face(order, i))
        .collect::<Result<Vec<_>>>()?;
    let left = run_on("remove_faces", &[("brep", body)], |k| {
        // the record's faces are the body's own: looked up in it, then mapped to their copies
        let (mut a, picked) = {
            let g = body.lock();
            if picked.iter().any(|f| !g.face_list().contains(f)) {
                return Ok(Err(Error::Argument));
            }
            let (a, map) = brep_copy_mapped(k, &g)?;
            let Some(picked) = face_copies(&map, &picked) else {
                return Ok(Err(Error::Argument));
            };
            (a, picked)
        };
        // an edit of the body, notified through the kernel's callbacks with its own attributes
        let removed = edit_brep(k, &mut a, |k, b, scope| {
            let editing = b.editing_enabled();
            remove_faces_notified(k, b, editing, &picked, scope.env)
        });
        if let Err(e) = removed {
            return Ok(Err(status(e)));
        }
        finish(k, a, Expect::FACES)
    })??;
    Ok(Body::new(left))
}

fn validate_face_indices(order: &Order, faces: &[usize]) -> Result<()> {
    if faces.is_empty() || faces.len() > MAX_FACES {
        return Err(Error::Argument);
    }
    let mut seen = HashSet::new();
    if faces
        .iter()
        .any(|&i| i >= order.faces.len() || !seen.insert(i))
    {
        return Err(Error::Argument);
    }
    Ok(())
}

/// Remove a selected groove whose two rims the kernel can close together. Returns the new
/// solid and its face and edge history in record order. If the two annular supports cannot
/// be identified, the selection gives `None` so another removal can try it.
/// The operand is unchanged, including when the kernel refuses the construction.
///
/// # Errors
/// Invalid face indices or repeated picks, the kernel's construction errors, or a result
/// that is not a valid outward solid.
pub fn remove_ring_groove(
    body: &Body,
    order: &Order,
    faces: &[usize],
) -> Result<Option<(Body, History)>> {
    validate_face_indices(order, faces)?;
    let (result, mapped) = body.copy_with_order(order)?;
    let picked = faces
        .iter()
        .map(|&i| order::face(&mapped, i))
        .collect::<Result<Vec<_>>>()?;
    let history = history::recorded_if_changed(&result, &mapped, Made::Plain, || {
        with_body("remove_ring_groove", &result, |k, b| {
            remove_selected_ring(k, b, &picked)
        })
    })?;
    let Some(history) = history else {
        return Ok(None);
    };
    // Recording materializes missing UV trims and clears the history tags.
    // Prove the resulting B-rep after those edits and return it with that proof.
    let (solid, proof) = run_taking("finish_ring_groove", &[("brep", &result)], |k| {
        finish_proved(k, result.take_held().0, Expect::SOLID)
    })??;
    Ok(Some((Body::held(solid, proof), history)))
}

/// Most cuts one [`split_edges`] or [`split_edges_at`] takes.
const MAX_EDGE_CUTS: usize = 4096;

/// Where a cut goes on its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CutAt {
    /// The edge's own parameter: its record's `interval` parameter (the `nurbs` form's, where
    /// the record has one), strictly inside the operand edge's record interval. It is mapped
    /// once onto the kernel's parameter (`RecordParameters`: a line's record parameter is its
    /// STEP parameter, the kernel's its NURB parameter), by the same map [`edge_cut_lands`]
    /// uses. The pieces of a cut edge keep its parameter, so a later cut needs no other map.
    Parameter(f64),
    /// A point: cut at the parameter of the nearest point of the piece of the edge it lies on,
    /// within that piece's tolerance (as [`split_edges_at`] cuts).
    Point([f64; 3]),
}

/// One cut: an operand edge and where on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeCut {
    /// The operand edge, its index in the order given.
    pub edge: usize,
    /// Where on it.
    pub at: CutAt,
}

/// What one cut did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CutMade {
    /// A new vertex, a record index of the result.
    Vertex(usize),
    /// The cut fell on a vertex already there: by the kernel's own test ([`edge_cut_lands`]),
    /// or, for a point, within the tolerance of a piece that holds it of that piece's end.
    OnVertex(usize),
    /// A point farther than its tolerance from every piece of its edge ([`CutAt::Point`] only).
    Missed,
}

/// A piece of a cut operand edge in the result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// The piece, a record index of the result.
    pub edge: usize,
    /// Its interval in the result's record: on the operand edge's record parameter.
    pub interval: [f64; 2],
}

/// What [`split_edges`] made.
pub struct EdgesSplit {
    /// The cut body and its history, in its record order; `None` where no cut made a vertex
    /// (every cut [`CutMade::OnVertex`] or [`CutMade::Missed`]): the operand stands.
    pub split: Option<(Body, History)>,
    /// One per cut, in the order given. Vertex indices are the result's (the operand's when
    /// `split` is `None`).
    pub cuts: Vec<CutMade>,
    /// Each operand edge a cut made a vertex on (its operand index, ascending), with its pieces
    /// in the result in increasing parameter.
    pub pieces: Vec<(usize, Vec<Piece>)>,
}

/// Where a cut on an operand edge would fall ([`edge_cut_lands`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lands {
    /// Strictly inside the edge: a cut there makes a new vertex.
    Inside,
    /// On the edge's start vertex, a record index of the operand.
    AtStart(usize),
    /// On the edge's end vertex, a record index of the operand.
    AtEnd(usize),
}

/// A copy of `body` (a sheet or a solid) with each cut made, in the order given: an edge may be
/// cut several times, each cut going on the piece that holds it. Each new vertex is the edge
/// curve's point at the cut's parameter, and the two pieces keep the edge's curve, its
/// parameter and its tolerance; faces, surfaces and other edges are not changed. History in
/// the result's record order: every face kept, each piece from its edge. A cut that falls on a
/// vertex already there is [`CutMade::OnVertex`] and edits nothing: one whose point meets an
/// end vertex of its piece within the larger of the edge's and the body's tolerance (as point
/// cuts always have), else one the split's own near-end test puts on an end. A point off its
/// edge is [`CutMade::Missed`].
///
/// So a piece is never shorter than its edge's tolerance where its end vertices' tolerances are
/// at least the edge's: the first rule keeps the cut farther than the edge's tolerance from
/// both ends' points, and the split keeps it at least each end vertex's tolerance along the
/// curve. A piece can come out shorter than the edge's tolerance (and fail the validity
/// check's edge length test) only beside an end vertex whose tolerance is below the edge's,
/// the cut within the gap between that vertex's point and its curve's end; on a curved piece,
/// also by the difference between the split's 10-sample length and the check's 5-sample one.
/// A solid result with such a piece is refused by its contract; a sheet's runs no check.
///
/// The result contract: a manifold solid in (`is_manifold_solid`) is finished as
/// [`split_edges_at`] finishes it, a proved solid; anything else must have faces. No proof of
/// the input is made. The operand is unchanged, on success and on every error.
///
/// # Errors
/// [`Error::Argument`] for no cuts, more than [`MAX_EDGE_CUTS`], an edge index past the edges,
/// a parameter or point that is not finite, or a parameter not strictly inside its operand
/// edge's record interval; [`Error::NotSolidBecause`] for a solid input whose result is not a
/// proved solid; the kernel's errors.
pub fn split_edges(body: &Body, order: &Order, cuts: &[EdgeCut]) -> Result<EdgesSplit> {
    let finite = |c: &EdgeCut| match c.at {
        CutAt::Parameter(t) => t.is_finite(),
        CutAt::Point(p) => p.iter().all(|x| x.is_finite()),
    };
    if cuts.is_empty()
        || cuts.len() > MAX_EDGE_CUTS
        || cuts
            .iter()
            .any(|c| c.edge >= order.edges.len() || !finite(c))
    {
        return Err(Error::Argument);
    }
    // each parameter strictly inside its operand edge's record interval, and its kernel
    // parameter, read from the operand
    let parameters = cuts
        .iter()
        .filter_map(|c| match c.at {
            CutAt::Parameter(s) => Some((c.edge, s)),
            CutAt::Point(_) => None,
        })
        .map(|(i, s)| Ok((order::edge(order, i)?, s)))
        .collect::<Result<Vec<_>>>()?;
    let mut kernel_parameters = if parameters.is_empty() {
        Vec::new()
    } else {
        read_body("split_edges", body, |k, b| {
            let mut maps = BTreeMap::new();
            let mut out = Vec::new();
            for &(e, s) in &parameters {
                let Some(t) = kernel_parameter(k, b, e, s, &mut maps)? else {
                    return Ok(None);
                };
                out.push(t);
            }
            Ok(Some(out))
        })?
        .ok_or(Error::Argument)?
    }
    .into_iter();
    let (result, mapped) = body.copy_with_order(order)?;
    let solid = read_body("split_edges", &result, |_, b| is_manifold_solid(b))?;
    let mut picked = Vec::new();
    for c in cuts {
        let at = match c.at {
            CutAt::Parameter(_) => {
                let t = kernel_parameters
                    .next()
                    .ok_or_else(|| Error::Internal("split_edges: a parameter unmapped".into()))?;
                KernelCutAt::Parameter(t)
            }
            CutAt::Point([x, y, z]) => KernelCutAt::Point(solidcore::math::Point3::new(x, y, z)),
        };
        picked.push((order::edge(&mapped, c.edge)?, at));
    }
    let mut done = None;
    let recorded = history::recorded_if_changed_in_order(&result, &mapped, Made::Plain, || {
        let cut = with_body("split_edges", &result, |k, b| cut_edges(k, b, &picked))?;
        let made = cut.made;
        done = Some(cut);
        Ok(made)
    })?;
    let cut = done.ok_or_else(|| Error::Internal("split_edges: the cut gave no answer".into()))?;
    let Some((history, record, out)) = recorded else {
        // nothing cut: the operand stands, its vertices named in its own order
        return Ok(EdgesSplit {
            split: None,
            cuts: cuts_made(&cut.cuts, &mapped.vertices)?,
            pieces: Vec::new(),
        });
    };
    let expect = if solid { Expect::SOLID } else { Expect::FACES };
    let (brep, proof) = run_taking("finish_split_edges", &[("brep", &result)], |k| {
        finish_proved(k, result.take_held().0, expect)
    })??;
    let made = cuts_made(&cut.cuts, &out.vertices)?;
    let pieces = pieces_made(&cut, cuts, &picked, &record, &out.edges)?;
    Ok(EdgesSplit {
        split: Some((Body::held(brep, proof), history)),
        cuts: made,
        pieces,
    })
}

/// Each cut's outcome, its vertex named by its index in `vertices` (a record order's).
fn cuts_made(made: &[KernelCutMade], vertices: &[VertexId]) -> Result<Vec<CutMade>> {
    let mut at: BTreeMap<VertexId, usize> = BTreeMap::new();
    for (i, &v) in vertices.iter().enumerate() {
        at.entry(v).or_insert(i);
    }
    let index = |v: VertexId| {
        at.get(&v).copied().ok_or_else(|| {
            Error::Internal("split_edges: a cut's vertex is not in the record".into())
        })
    };
    made.iter()
        .map(|m| match *m {
            KernelCutMade::Vertex(v) => index(v).map(CutMade::Vertex),
            KernelCutMade::OnVertex(v) => index(v).map(CutMade::OnVertex),
            KernelCutMade::Missed => Ok(CutMade::Missed),
            KernelCutMade::Unanswered => Err(Error::Internal(
                "split_edges: the kernel's split named no vertex".into(),
            )),
        })
        .collect()
}

/// The pieces of each operand edge a cut made a vertex on (operand index ascending), each a
/// record index of `edges` (the result's record order) with its interval in `record` (the
/// result's), in increasing parameter.
fn pieces_made(
    cut: &EdgesCut,
    cuts: &[EdgeCut],
    picked: &[(EdgeId, KernelCutAt)],
    record: &solidcore_record::brep::Brep,
    edges: &[EdgeId],
) -> Result<Vec<(usize, Vec<Piece>)>> {
    // the result's record edges of each kernel edge (more than one where the record splits an
    // edge only sheet faces use more than twice)
    let mut at: BTreeMap<EdgeId, Vec<usize>> = BTreeMap::new();
    for (r, &e) in edges.iter().enumerate() {
        at.entry(e).or_default().push(r);
    }
    let operands: BTreeMap<usize, EdgeId> = cuts
        .iter()
        .zip(picked)
        .map(|(c, &(e, _))| (c.edge, e))
        .collect();
    let mut out = Vec::new();
    for (i, e) in operands {
        let Some(list) = cut.pieces.get(&e).filter(|l| l.len() > 1) else {
            continue;
        };
        let mut of = Vec::new();
        for x in list {
            let Some(records) = at.get(x) else {
                return Err(Error::Internal(
                    "split_edges: a piece is not in the record".into(),
                ));
            };
            for &edge in records {
                let Some(piece) = record.edges.get(edge) else {
                    return Err(Error::Internal(
                        "split_edges: a piece is not in the record".into(),
                    ));
                };
                of.push(Piece {
                    edge,
                    interval: piece.interval,
                });
            }
        }
        of.sort_by(|a, b| {
            a.interval[0]
                .total_cmp(&b.interval[0])
                .then(a.interval[1].total_cmp(&b.interval[1]))
                .then(a.edge.cmp(&b.edge))
        });
        out.push((i, of));
    }
    Ok(out)
}

/// Where a cut at `t` on operand edge `edge` (its index in `order`) would fall, without
/// cutting, decided as [`split_edges`] decides it: on an end vertex whose point meets the
/// curve's point at `t` within the larger of the edge's and the body's tolerance (the rule
/// point cuts follow), else by the split's own near-end test ([`split_lands`]). So
/// a lone cut by [`split_edges`] at `t` makes a new vertex where this answers
/// [`Lands::Inside`] and is [`CutMade::OnVertex`] of the end vertex this names otherwise. It
/// edits nothing, not even the inexact mark the split puts on an end it reaches by length.
///
/// It answers for the uncut edge only. Among several cuts on one edge, each falls on the piece
/// an earlier cut left, whose ends include the earlier cuts' vertices: two parameters closer
/// than the tolerance both answer [`Lands::Inside`] here, while [`split_edges`] makes the
/// second [`CutMade::OnVertex`] of the first's vertex. A caller placing several cuts merges
/// those closer than the tolerance itself.
///
/// # Errors
/// [`Error::Argument`] for an edge index past the edges, or a `t` that is not finite or not
/// strictly inside the edge's record interval; the kernel's errors.
pub fn edge_cut_lands(body: &Body, order: &Order, edge: usize, t: f64) -> Result<Lands> {
    if edge >= order.edges.len() || !t.is_finite() {
        return Err(Error::Argument);
    }
    let e = order::edge(order, edge)?;
    read_body("edge_cut_lands", body, |k, b| {
        let Some(t) = kernel_parameter(k, b, e, t, &mut BTreeMap::new())? else {
            return Ok(None);
        };
        let index = |v: VertexId| {
            order.vertices.iter().position(|&w| w == v).ok_or_else(|| {
                SolidError::invalid_input(
                    "trim::edge_cut_lands",
                    "the record order names no vertex at the edge's end",
                )
            })
        };
        Ok(Some(match parameter_lands(k, b, e, t)? {
            SplitLands::Inside => Lands::Inside,
            SplitLands::AtStart(v) => Lands::AtStart(index(v)?),
            SplitLands::AtEnd(v) => Lands::AtEnd(index(v)?),
        }))
    })?
    .ok_or(Error::Argument)
}

/// Each edge given (by its index in `order`) cut at the point given with it, a point of the
/// edge strictly inside it: a vertex put there and the edge made two pieces on its own curve.
/// The faces, their surfaces and the other edges are not changed. An edge may be given more
/// than once, each point cutting the piece it lies on. Returns the new solid and its face and
/// edge history in record order, each piece from its edge; `None` where no point cut an edge
/// (each at an end of its edge, or off it by more than the edge's tolerance). The operand is
/// unchanged.
///
/// Its result is always a proved solid, so a sheet is refused: the boolean's crease split
/// runs it after every boolean and passes over its errors, so it keeps its own path (a sheet
/// cut is [`split_edges`]'s).
///
/// # Errors
/// [`Error::Argument`] for no cuts, more than [`MAX_EDGE_CUTS`], an edge index past the edges
/// or a point that is not finite; the kernel's edit, or a result that is not a valid solid.
pub fn split_edges_at(
    body: &Body,
    order: &Order,
    cuts: &[(usize, [f64; 3])],
) -> Result<Option<(Body, History)>> {
    if cuts.is_empty()
        || cuts.len() > MAX_EDGE_CUTS
        || cuts
            .iter()
            .any(|(i, p)| *i >= order.edges.len() || p.iter().any(|x| !x.is_finite()))
    {
        return Err(Error::Argument);
    }
    let (result, mapped) = body.copy_with_order(order)?;
    let picked = cuts
        .iter()
        .map(|&(i, [x, y, z])| {
            Ok((
                order::edge(&mapped, i)?,
                KernelCutAt::Point(solidcore::math::Point3::new(x, y, z)),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let history = history::recorded_if_changed(&result, &mapped, Made::Plain, || {
        with_body("split_edges_at", &result, |k, b| {
            cut_edges(k, b, &picked).map(|cut| cut.made)
        })
    })?;
    let Some(history) = history else {
        return Ok(None);
    };
    let (solid, proof) = run_taking("finish_split_edges", &[("brep", &result)], |k| {
        finish_proved(k, result.take_held().0, Expect::SOLID)
    })??;
    Ok(Some((Body::held(solid, proof), history)))
}

/// Where one cut goes on its edge of the copy.
#[derive(Clone, Copy, Debug)]
pub(crate) enum KernelCutAt {
    /// A kernel parameter of the edge ([`kernel_parameter`]).
    Parameter(f64),
    Point(solidcore::math::Point3),
}

/// What one cut did on the copy, by kernel vertex.
#[derive(Clone, Copy, Debug)]
enum KernelCutMade {
    Vertex(VertexId),
    OnVertex(VertexId),
    Missed,
    /// The kernel's split neither cut nor named the end it fell on (never seen: its parameter
    /// is inside the piece's interval and editing is on).
    Unanswered,
}

/// What [`cut_edges`] did.
pub(crate) struct EdgesCut {
    /// Whether a cut made a vertex.
    pub(crate) made: bool,
    /// Each cut's outcome, in order.
    cuts: Vec<KernelCutMade>,
    /// Each edge given and its pieces, in the order the cuts made them.
    pieces: BTreeMap<EdgeId, Vec<EdgeId>>,
}

impl crate::session::Answer for EdgesCut {}

/// [`split_edges`]' and [`split_edges_at`]'s edit: each edge of `cuts` cut on the piece of it
/// the cut is on. A point goes on the piece nearest it within the piece's tolerance, strictly
/// inside it (its ends' points more than the piece's tolerance away), at the parameter of its
/// nearest point; a parameter goes on the piece whose interval holds it, and falls on an end
/// vertex of that piece where its curve point meets it as a point cut's would ([`end_met`]).
/// Either is cut by the kernel's split, which refuses a parameter near an end and names that
/// end.
pub(crate) fn cut_edges(
    k: &mut Kernel,
    b: &mut Brep,
    cuts: &[(EdgeId, KernelCutAt)],
) -> solidcore::Result<EdgesCut> {
    // each edge given and the pieces the cuts so far made of it
    let mut pieces: BTreeMap<EdgeId, Vec<EdgeId>> = BTreeMap::new();
    let mut made = false;
    let mut outcomes = Vec::new();
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let mut run = || -> solidcore::Result<()> {
        for &(e, at) in cuts {
            let on: Vec<EdgeId> = pieces.entry(e).or_insert_with(|| vec![e]).clone();
            let picked = match at {
                KernelCutAt::Point(p) => point_on(k, b, &on, p)?,
                KernelCutAt::Parameter(t) => {
                    let x = parameter_on(b, &on, t)?;
                    match parameter_end(k, b, x, t)? {
                        Some(v) => Err(KernelCutMade::OnVertex(v)),
                        None => Ok((x, t)),
                    }
                }
            };
            let (x, t) = match picked {
                Ok(xt) => xt,
                Err(outcome) => {
                    outcomes.push(outcome);
                    continue;
                }
            };
            let out = with_kernel_callbacks(k, b, |k, b, env| {
                solidcore::topology::brep::p9::make_vertex_split_edge(k, b, x, t, env, &curve_ref)
            })?;
            b.refresh_cached_topology();
            let outcome = match (out.split, out.edges) {
                (true, Some(two)) => {
                    if let Some(list) = pieces.get_mut(&e) {
                        for n in two {
                            if !list.contains(&n) {
                                list.push(n);
                            }
                        }
                    }
                    made = true;
                    out.vertex
                        .map_or(KernelCutMade::Unanswered, KernelCutMade::Vertex)
                }
                (true, None) => KernelCutMade::Unanswered,
                (false, _) => out
                    .vertex
                    .map_or(KernelCutMade::Unanswered, KernelCutMade::OnVertex),
            };
            outcomes.push(outcome);
        }
        Ok(())
    };
    let r = run();
    b.set_editing_enabled(editing);
    r.map(|()| EdgesCut {
        made,
        cuts: outcomes,
        pieces,
    })
}

/// The piece of `on` a point cut goes on, and its parameter there: of the pieces within their
/// tolerance of `p` whose ends are not, the nearest (the first of equals). Where there is
/// none, what the cut is: on the end vertex of the first piece within its tolerance of `p`
/// whose end is too (that piece's start before its end), else missed.
fn point_on(
    k: &Kernel,
    b: &Brep,
    on: &[EdgeId],
    p: solidcore::math::Point3,
) -> solidcore::Result<std::result::Result<(EdgeId, f64), KernelCutMade>> {
    let mut best: Option<(EdgeId, f64, f64)> = None;
    let mut at_end = None;
    for &x in on {
        let Some(c) = solidcore::query::edge::closest_point(k, b, x, p)? else {
            continue;
        };
        let (tol, met) = end_met(b, x, p)?;
        if c.distance <= tol {
            if met.is_none() {
                if best.is_none_or(|(_, _, d)| c.distance < d) {
                    best = Some((x, c.parameter, c.distance));
                }
            } else if at_end.is_none() {
                at_end = met;
            }
        }
    }
    Ok(match (best, at_end) {
        (Some((x, t, _)), _) => Ok((x, t)),
        (None, Some(v)) => Err(KernelCutMade::OnVertex(v)),
        (None, None) => Err(KernelCutMade::Missed),
    })
}

/// The tolerance a point cut on piece `x` is held to, the larger of the edge's and the body's,
/// and the end vertex of `x` a cut at `p` falls on: the first of its start and end whose point
/// meets `p` within that tolerance (`points_meet`). The rule point cuts have always followed
/// ([`split_edges_at`]); parameter cuts and [`edge_cut_lands`] follow it too, at the curve's
/// point ([`parameter_end`]). A cut it lets through is farther than the edge's tolerance from
/// both of its piece's end vertices, so neither new piece is shorter than its tolerance (the
/// validity check's edge length test), to the gap between an end vertex and its curve's end.
fn end_met(
    b: &Brep,
    x: EdgeId,
    p: solidcore::math::Point3,
) -> solidcore::Result<(f64, Option<VertexId>)> {
    let tol = b.edge(x)?.tolerance.max(b.tolerance());
    let (s, z) = edge::start_end_vertices(b, x)?;
    let mut met = None;
    for v in [s, z].into_iter().flatten() {
        let meets =
            solidcore::query::vertex_meet::points_meet(vertex::point(b, v)?, tol, p, 0.0).is_some();
        if meets && met.is_none() {
            met = Some(v);
        }
    }
    Ok((tol, met))
}

/// The end vertex of piece `x` a cut at its kernel parameter `t` falls on by [`end_met`], at the
/// edge curve's point at `t`.
fn parameter_end(k: &Kernel, b: &Brep, x: EdgeId, t: f64) -> solidcore::Result<Option<VertexId>> {
    let curve =
        b.edge(x)?.curve.as_ref().ok_or_else(|| {
            SolidError::invalid_input("trim::split_edges", "an edge without a curve")
        })?;
    Ok(end_met(b, x, curve.evaluate_point(k, t)?)?.1)
}

/// Where a cut at kernel parameter `t` on the uncut edge `e` falls, as [`cut_edges`] decides it:
/// on an end vertex by [`parameter_end`] (the start where it is both ends' vertex), else by
/// the split's own test ([`split_lands`]).
fn parameter_lands(k: &Kernel, b: &Brep, e: EdgeId, t: f64) -> solidcore::Result<SplitLands> {
    match parameter_end(k, b, e, t)? {
        Some(v) if edge::start_vertex(b, e)? == Some(v) => Ok(SplitLands::AtStart(v)),
        Some(v) => Ok(SplitLands::AtEnd(v)),
        None => split_lands(k, b, e, t),
    }
}

/// The piece of `on` a cut at kernel parameter `t` goes on: of the pieces starting at or before
/// `t`, the one starting last (so the upper of two at a cut already made there), and the first
/// piece for a `t` before every start. The pieces part the edge's kernel interval, and `t` maps
/// a record parameter strictly inside the edge's record interval. Only a line's map rounds: a
/// conic's and a spline's record parameter is the kernel's, and the record moves a spline's
/// interval ends onto its knots only inward, so its record interval lies inside the kernel's.
/// So `t` is inside the kernel interval, or past an end by a line map's rounding, where the
/// split's own test puts it on that end.
fn parameter_on(b: &Brep, on: &[EdgeId], t: f64) -> solidcore::Result<EdgeId> {
    let mut at: Option<(EdgeId, f64)> = None;
    let mut first: Option<(EdgeId, f64)> = None;
    for &x in on {
        let start = b.edge(x)?.interval.min();
        if start <= t && at.is_none_or(|(_, s)| start > s) {
            at = Some((x, start));
        }
        if first.is_none_or(|(_, s)| start < s) {
            first = Some((x, start));
        }
    }
    at.or(first)
        .map(|(x, _)| x)
        .ok_or_else(|| SolidError::invalid_input("trim::split_edges", "a cut edge without pieces"))
}

/// The kernel parameter of record parameter `s` on edge `e` (the record's parameters of each
/// edge read once, in `maps`): the one map [`split_edges`] and [`edge_cut_lands`] both use, so
/// they always agree. `None` where `s` is not strictly inside the edge's record interval.
fn kernel_parameter(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    s: f64,
    maps: &mut BTreeMap<EdgeId, RecordParameters>,
) -> solidcore::Result<Option<f64>> {
    let edge = b.edge(e)?;
    let curve = edge
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input("trim::split_edges", "an edge without a curve"))?;
    let map = if let Some(map) = maps.get(&e) {
        *map
    } else {
        let map = RecordParameters::of(k, curve, &edge.interval)?;
        maps.insert(e, map);
        map
    };
    let [lo, hi] = map.interval;
    let inside = lo < s && s < hi;
    if !inside {
        return Ok(None);
    }
    map.kernel(k, curve, s).map(Some)
}

/// Try an annular closure on the selected faces of the copy.
pub(crate) fn remove_selected_ring(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[FaceId],
) -> solidcore::Result<bool> {
    match recognize_ring_groove(k, b, picked) {
        Ok(Some(mut groove)) => Ok(groove.do_defeature(k)?.is_empty()),
        Err(e)
            if e.is_unported_or_cancelled()
                || matches!(e, SolidError::PreparationRequired { .. }) =>
        {
            Err(e)
        }
        // A failed probe says nothing about whether an ordinary fillet chain can come off.
        Ok(None) | Err(_) => Ok(false),
    }
}

fn recognize_ring_groove<'a>(
    k: &mut Kernel,
    b: &'a mut Brep,
    picked: &[FaceId],
) -> solidcore::Result<Option<FeatureExecutive<'a>>> {
    let mut feature = FeatureExecutive::new(k, b)?;
    let Some(i) = feature.add_feature(
        k,
        picked,
        RebuildBrepType::ExtendSurface,
        RebuildBrepType::FromOtherBrep,
    )?
    else {
        return Ok(None);
    };
    let selection: HashSet<_> = picked.iter().copied().collect();
    // add_feature partitions from the first selected face. Never accept a subset
    // of a disconnected selection as the requested groove.
    if !feature.features().get(i).is_some_and(|f| {
        f.faces.len() == selection.len() && f.faces.iter().all(|face| selection.contains(face))
    }) || feature.annular_supports(k, i)?.is_none()
    {
        return Ok(None);
    }
    Ok(Some(feature))
}
