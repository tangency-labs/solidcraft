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
//! Faces are record indices ([`Order`]). Ops sequences the kernel's calls and compares what they
//! return; it computes nothing. Every operation works on a copy: its operands are unchanged.

use std::collections::{BTreeMap, HashSet};

use solidcore::blend::feature_executive::{EndCap, FeatureExecutive, RebuildBrepType};
use solidcore::blend::fillet_removal::ring::bands_left_without_area;
use solidcore::boolean::api_brep::boolean_with_curves;
use solidcore::boolean::operand_tolerances::matched_tolerances;
use solidcore::curve::curve::Curve as KCurve;
use solidcore::geom::a_object::BooleanOperation;
use solidcore::geom::tol::are_same_to_tol;
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::face_internal_point;
use solidcore::topology::brep::p1 as brep_p1;
use solidcore::topology::brep::p10::merge_curves_on_surface;
use solidcore::topology::brep::p2::{is_manifold_solid, is_sheets};
use solidcore::topology::brep::p3::{
    brep_copy, brep_copy_mapped, edit_brep, with_kernel_callbacks,
};
use solidcore::topology::brep::p5::remove_faces_notified;
use solidcore::topology::edgeuse::p1::edge_is_lamina;
use solidcore::topology::face::p4 as face_p4;
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::topology::{edge, vertex, Brep, EdgeId, FaceId, NamingScheme, VertexId};
use solidcore::{EntityRef, SolidError};

use crate::body::{finish, finish_proved, Body, Expect};
use crate::error::status;
use crate::history::{self, History, Made};
use crate::order::{self, Order};
use crate::session::{read_body, run_on, run_taking, with_body};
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
/// imprint did not make; the imprint's common edges delimit the regions. Original face joins
/// remain traversable unless the cutter meets them. `body` may be a closed sheet
/// ([`is_sheets_open_or_closed`]). With `closed`, it may also be a closed manifold body that
/// holds material (a closed sheet a caller keeps as one), whose regions are cut the same way.
/// `cutter` says what `sheet` must be: one or more sheets, open or closed, or a closed manifold
/// solid, whose faces cut as a sheet's do. Both operands are unchanged.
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
) -> Result<(Body, Order, Vec<usize>, f64)> {
    fn root(region: &[usize], mut i: usize) -> Result<usize> {
        for _ in 0..=region.len() {
            let next = *region.get(i).ok_or(Error::Exception)?;
            if next == i {
                return Ok(i);
            }
            i = next;
        }
        Err(Error::Exception)
    }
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
        let intersection = boolean_with_curves(k, a, t, BooleanOperation::Imprint)?;
        let cut = match finish(k, intersection.outcome.result, Expect::FACES)? {
            Ok(cut) => cut,
            Err(error) => return Ok(Err(error)),
        };
        let tolerance = cut.tolerance();
        Ok(Ok((cut, intersection.intersection_edges, tolerance)))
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
            let a = root(&region, first.face as usize)?;
            let b = root(&region, other.face as usize)?;
            *region.get_mut(a.max(b)).ok_or(Error::Exception)? = a.min(b);
        }
    }
    let region = (0..region.len())
        .map(|i| root(&region, i))
        .collect::<Result<Vec<_>>>()?;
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
    Ok((cut, order, region, tolerance))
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
/// intersection does not separate the target; [`Error::Unsupported`] for an ambiguous pick;
/// the kernel's errors.
pub fn trim_sheet(body: &Body, sheet: &Body, points: &[[f64; 3]]) -> Result<Body> {
    region_picks_ok(points)?;
    let (cut, order, region, tolerance) =
        sheet_regions("trim_sheet", body, sheet, false, Cutter::Sheets)?;
    let kept = picked_regions(&cut, &order, &region, tolerance, points)?;
    regions_kept(cut, &order, &region, &kept)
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
    let (cut, order, region, tolerance) =
        sheet_regions("trim_sheet_by_solid", body, solid, true, Cutter::Solid)?;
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
    regions_kept(cut, &order, &region, &kept)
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
/// the regions not in `kept`: `cut` itself where every region is kept.
///
/// # Errors
/// Those of [`remove_faces`].
fn regions_kept(cut: Body, order: &Order, region: &[usize], kept: &[usize]) -> Result<Body> {
    let dropped: Vec<usize> = region
        .iter()
        .enumerate()
        .filter_map(|(f, r)| (!kept.contains(r)).then_some(f))
        .collect();
    if dropped.is_empty() {
        Ok(cut)
    } else {
        remove_faces(&cut, order, &dropped)
    }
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
/// [`Error::CurveDoesNotCut`] when the intersection does not separate the target; the kernel's
/// errors.
pub fn split_sheet(body: &Body, sheet: &Body) -> Result<Vec<Body>> {
    let (cut, order, region, _) = sheet_regions("split_sheet", body, sheet, true, Cutter::Sheets)?;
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
            remove_faces(&cut, &order, &others)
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
    remove_extended_feature(body, order, faces, true, None)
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
    remove_extended_feature(body, order, faces, false, None)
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
    remove_extended_feature(body, order, faces, false, Some(distance))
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
    remove_extended_feature_capped(body, order, faces, false, distance, &caps)
}

/// [`remove_extending_neighbours`], and where solidcore's own distance leaves the patch open
/// (a long round's loop extends a curved neighbour round past where it meets the others),
/// [`remove_extending_neighbours_by`] a quarter, a sixteenth and a sixty-fourth of the body's
/// size (the diagonal of its exact box). Where none closes it, the same again with
/// [`remove_extending_neighbours_capping_round_ends`]: a neighbour that runs a picked round on
/// past its end (the next round of a tangent chain, whose extension only touches the others)
/// is capped across that end, so the round's sharp edge stops there in a flat face; a capped
/// try that fails is followed by a shorter one, one that does not close ends the search. `None`
/// where no try closes the loop; a try that fails is passed over like one that does not close.
///
/// # Errors
/// [`Error::Cancelled`] when the work is cancelled; the error of the body's box.
pub fn remove_extending_neighbours_retrying(
    body: &Body,
    order: &Order,
    faces: &[usize],
) -> Result<Option<(Body, History)>> {
    let passed_over = |e: Error| match e {
        Error::Cancelled => Err(e),
        _ if crate::cancel::is_cancelled() => Err(Error::Cancelled),
        _ => Ok(None),
    };
    if let Some(removed) = remove_extending_neighbours(body, order, faces).or_else(passed_over)? {
        return Ok(Some(removed));
    }
    let shorter = read_body("remove_extending_neighbours_retrying", body, |k, b| {
        solidcore::blend::feature_executive::shorter_ext_dists(k, b)
    })?;
    for d in shorter {
        if let Some(removed) =
            remove_extending_neighbours_by(body, order, faces, d).or_else(passed_over)?
        {
            return Ok(Some(removed));
        }
    }
    for d in [None].into_iter().chain(shorter.map(Some)) {
        match remove_extending_neighbours_capping_round_ends(body, order, faces, d) {
            Ok(Some(removed)) => return Ok(Some(removed)),
            // no round end to cap, or capped it does not close: a shorter distance changes
            // neither
            Ok(None) => return Ok(None),
            Err(e) => passed_over(e).map(drop)?,
        }
    }
    Ok(None)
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

fn remove_extended_feature(
    body: &Body,
    order: &Order,
    faces: &[usize],
    crossing_pair: bool,
    distance: Option<f64>,
) -> Result<Option<(Body, History)>> {
    remove_extended_feature_capped(body, order, faces, crossing_pair, distance, &[])
}

/// `caps` name faces of `body` itself; they are capped in its copy.
fn remove_extended_feature_capped(
    body: &Body,
    order: &Order,
    faces: &[usize],
    crossing_pair: bool,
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
    let operation = if crossing_pair {
        "remove_feature_with_crossing_patches"
    } else {
        "remove_extending_neighbours"
    };
    let boundary_count = if crossing_pair { 2 } else { 1 };
    let mut trimmed = false;
    let history = history::recorded(&result, &mapped, Made::Plain, || {
        trimmed = with_body(operation, &result, |k, b| {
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
            if !executive.do_defeature(k)?.is_empty() {
                return Ok(false);
            }
            if crossing_pair {
                return Ok(executive
                    .features()
                    .get(i)
                    .is_some_and(|feature| feature.trimmed_crossing_base_patches));
            }
            drop(executive);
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

/// Most cuts one [`split_edges_at`] takes.
const MAX_EDGE_CUTS: usize = 4096;

/// Each edge given (by its index in `order`) cut at the point given with it, a point of the
/// edge strictly inside it: a vertex put there and the edge made two pieces on its own curve.
/// The faces, their surfaces and the other edges are not changed. An edge may be given more
/// than once, each point cutting the piece it lies on. Returns the new solid and its face and
/// edge history in record order, each piece from its edge; `None` where no point cut an edge
/// (each at an end of its edge, or off it by more than the edge's tolerance). The operand is
/// unchanged.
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
                solidcore::math::Point3::new(x, y, z),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let history = history::recorded_if_changed(&result, &mapped, Made::Plain, || {
        with_body("split_edges_at", &result, |k, b| cut_edges(k, b, &picked))
    })?;
    let Some(history) = history else {
        return Ok(None);
    };
    let (solid, proof) = run_taking("finish_split_edges", &[("brep", &result)], |k| {
        finish_proved(k, result.take_held().0, Expect::SOLID)
    })??;
    Ok(Some((Body::held(solid, proof), history)))
}

/// [`split_edges_at`]'s edit: each edge of `cuts` cut at its point, on the piece of it the point
/// lies on, strictly inside that piece (its ends' points more than the piece's tolerance away).
/// Whether any cut was made.
fn cut_edges(
    k: &mut Kernel,
    b: &mut Brep,
    cuts: &[(EdgeId, solidcore::math::Point3)],
) -> solidcore::Result<bool> {
    // each edge given and the pieces the cuts so far made of it
    let mut pieces: BTreeMap<EdgeId, Vec<EdgeId>> = BTreeMap::new();
    let mut made = false;
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let mut run = || -> solidcore::Result<()> {
        for &(e, p) in cuts {
            let on: Vec<EdgeId> = pieces.entry(e).or_insert_with(|| vec![e]).clone();
            let mut best: Option<(EdgeId, f64, f64)> = None;
            for x in on {
                let Some(c) = solidcore::query::edge::closest_point(k, b, x, p)? else {
                    continue;
                };
                let tol = b.edge(x)?.tolerance.max(b.tolerance());
                let (s, z) = edge::start_end_vertices(b, x)?;
                let mut off_ends = true;
                for v in [s, z].into_iter().flatten() {
                    off_ends &= solidcore::query::vertex_meet::points_meet(
                        vertex::point(b, v)?,
                        tol,
                        p,
                        0.0,
                    )
                    .is_none();
                }
                if c.distance <= tol && off_ends && best.is_none_or(|(_, _, d)| c.distance < d) {
                    best = Some((x, c.parameter, c.distance));
                }
            }
            let Some((x, t, _)) = best else {
                continue;
            };
            let out = with_kernel_callbacks(k, b, |k, b, env| {
                solidcore::topology::brep::p9::make_vertex_split_edge(k, b, x, t, env, &curve_ref)
            })?;
            b.refresh_cached_topology();
            if let (true, Some(two)) = (out.split, out.edges) {
                if let Some(list) = pieces.get_mut(&e) {
                    for n in two {
                        if !list.contains(&n) {
                            list.push(n);
                        }
                    }
                }
                made = true;
            }
        }
        Ok(())
    };
    let r = run();
    b.set_editing_enabled(editing);
    r.map(|()| made)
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
