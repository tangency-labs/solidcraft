//! Planar prisms: booleans of planar regions, the extrusion of planar material, whether a body
//! is a uniform prism (its section) or the same prism as another, and edges read in a plane.
//!
//! Each is a recipe of kernel calls (`solidcore::prism`): the kernel checks the profiles, splits
//! their loops, makes their curves, reads sheets back as regions, extrudes a region and proves a
//! prism; ops sequences those with the kernel's planar faces and 2D boolean, the record's
//! planar profiles and planes converted by `solidcore-convert` ([`convert::region2`],
//! [`convert::plane`] and back). It computes no geometric quantity.
//!
//! The booleans keep free-form curves exact: every boundary of a result is a piece of an
//! operand's boundary, cut where it crosses the other, never refitted.
//!
//! [`fill_channel`] is the kernel's channel fill (`solidcore::prism::fill`) in the record's
//! types, its typed refusal with the size that builds returned as a value; [`bridge_walls`] the
//! kernel's walls cut back to the line touching both (`solidcore::prism::bridge`), the same way.

// The range tests refuse NaN by negation (`!(x > y)`), kept as written.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use cad_geom::aabb2::Aabb2;
use cad_geom::disjoint::root;
use cad_geom::half_spaces::{kept_in_plane, Kept};
use cad_geom::profile::Region2Geom as _;
use solidcore::blend::fillet_section::interval::Ivl;
use solidcore::boolean::api_brep::{boolean_2d, boolean_2d_with_edge_history, Boolean2dOutcome};
use solidcore::boolean::edge_history::{BoundaryHistory, EdgeSources};
use solidcore::error::Reason;
use solidcore::eval::Frame;
use solidcore::kernel::{Kernel, Tolerances};
use solidcore::primitive::api_trim_ops::{create_planar_faces, create_planar_faces_with_edges};
use solidcore::primitive::primitive_creation::Boolean2d;
use solidcore::prism::{
    bridge, extrude, fill, measure, profile as kp, reach, read, section, section_measure, sheet,
};
use solidcore::topology::EdgeId;
use solidcore::Brep;
use solidcore_convert as convert;
use solidcore_record::{
    BoundaryLoop, InputBoundary, Loop2, Plane, Region2, RegionWithHistory, Seg2, Vec2, Vec3,
};

pub use solidcore::error::fill::{FillFailure, FillSide};
pub use solidcore::prism::fill::{Contour, FillNote, FillOptions};
pub use solidcore::prism::measure::Interval;
pub use solidcore::prism::placement::{LoopPlacement, Nesting};
pub use solidcore::prism::profile::ProfileRefusal;

use crate::body::Contract;
use crate::body::{finish, Body, Expect};
use crate::boolean::{union_all_with, BooleanOp};
use crate::order::{self, Order};
use crate::session::{read_body, run, run_on, Answer};
use crate::{Error, Result};

/// Whether a generated cubic matches a trimmed interval of a source cubic, in either direction.
/// Other segment kinds give false.
#[must_use]
pub fn cubic_contains(source: &Seg2, piece: &Seg2) -> bool {
    convert::seg2(source).cubic_contains(&convert::seg2(piece))
}

/// The tolerance (mm) the planar booleans take: at least this.
pub const MIN_TOLERANCE: f64 = 1e-9;
/// ... and at most this.
pub const MAX_TOLERANCE: f64 = 1.0;
/// The tolerance the planar extrusion closes and splits its loops with (mm).
pub const EXTRUDE_TOLERANCE: f64 = 1e-7;

/// Circular buffer of a line-and-arc path, with round ends and joins. The exact elementary
/// pieces come from the shared planar maths and are joined by the planar boolean.
pub fn buffer_planar_path(segments: &[Seg2], radius: f64) -> Result<Vec<Region2>> {
    if segments.len() > kp::MAX_SEGMENTS || !radius.is_finite() || radius <= 0.0 {
        return Err(Error::Argument);
    }
    let mut pieces = Vec::new();
    for segment in segments {
        pieces.extend(cad_geom::buffer::segment(segment, radius).map_err(|_| Error::Argument)?);
    }
    let Some((first, rest)) = pieces.split_first() else {
        return Ok(Vec::new());
    };
    planar_regions_boolean(
        std::slice::from_ref(first),
        rest,
        BooleanOp::Union,
        EXTRUDE_TOLERANCE,
    )
}

/// Round offset of planar regions bounded by lines and circular arcs. Positive distances add
/// the boundary's circular buffer; negative distances remove it, including around holes.
/// A region that vanishes under an inward offset returns no material.
pub fn offset_planar_regions(regions: &[Region2], distance: f64) -> Result<Vec<Region2>> {
    if !distance.is_finite() {
        return Err(Error::Argument);
    }
    if distance == 0.0 {
        return Ok(regions.to_vec());
    }
    let Some((first, rest)) = regions.split_first() else {
        return Ok(Vec::new());
    };
    let regions = planar_regions_boolean(
        std::slice::from_ref(first),
        rest,
        BooleanOp::Union,
        EXTRUDE_TOLERANCE,
    )?;
    let mut segments = Vec::new();
    for segment in regions
        .iter()
        .flat_map(Region2::loops)
        .flat_map(|loop_| &loop_.segs)
    {
        if segments.len() >= kp::MAX_SEGMENTS {
            return Err(Error::Argument);
        }
        segments.push(*segment);
    }
    let boundary = buffer_planar_path(&segments, distance.abs())?;
    let operation = if distance > 0.0 {
        BooleanOp::Union
    } else {
        BooleanOp::Subtract
    };
    planar_regions_boolean(&regions, &boundary, operation, EXTRUDE_TOLERANCE)
}

/// Subtract many planar openings without sending independent holes through a boolean.
/// Bounding boxes group touching openings, including the base's existing holes. Only each
/// group is united; groups clear inside material become holes directly. Groups reaching an
/// outer edge are cut before independent holes are attached. The second result counts groups
/// that could not be built within the planar boolean's profile limits; existing base holes
/// from such groups are retained. No partial cut from a refused group is applied.
pub fn subtract_planar_openings(
    base: &[Region2],
    openings: &[Region2],
) -> Result<(Vec<Region2>, usize)> {
    use cad_geom::prelude::*;
    use cad_geom::Aabb2;
    let bounds = |lp: &Loop2| {
        lp.segs
            .iter()
            .fold(Aabb2::EMPTY, |b, s| b.union(&s.bounds()))
    };
    let mut result = Vec::new();
    let mut skipped = 0usize;
    for region in base {
        let extent = bounds(&region.outer).inflated(EXTRUDE_TOLERANCE);
        let local: Vec<Region2> = openings
            .iter()
            .filter(|opening| extent.meets(&bounds(&opening.outer)))
            .cloned()
            .collect();
        // Each base region owns its holes. A material island inside another region's cutout
        // must receive its own openings, independently of that enclosing cutout's union.
        let (regions, count) =
            subtract_planar_openings_in_region(std::slice::from_ref(region), &local)?;
        result.extend(regions);
        skipped = skipped.saturating_add(count);
    }
    Ok((result, skipped))
}

fn subtract_planar_openings_in_region(
    base: &[Region2],
    openings: &[Region2],
) -> Result<(Vec<Region2>, usize)> {
    use cad_geom::prelude::*;
    use cad_geom::{Aabb2, Aabb3};

    let bounds = |lp: &Loop2| {
        lp.segs
            .iter()
            .fold(Aabb2::EMPTY, |b, s| b.union(&s.bounds()))
    };
    let mut material = Vec::new();
    let mut tools = openings.to_vec();
    let mut originals = vec![false; tools.len()];
    for region in base {
        let outer = Region2 {
            outer: region.outer.clone(),
            holes: Vec::new(),
        };
        checked(
            std::iter::once(&convert::region2(&outer)),
            EXTRUDE_TOLERANCE,
        )?;
        material.push(outer);
        for hole in &region.holes {
            tools.push(Region2 {
                outer: hole.ccw(),
                holes: Vec::new(),
            });
            originals.push(true);
        }
    }
    // All boxes lie in Z=0; line and arc bounds are analytic, never bounds of their display
    // chords.
    let boxes: Vec<Aabb3> = tools
        .iter()
        .map(|r| {
            let b = bounds(&r.outer).inflated(EXTRUDE_TOLERANCE);
            Aabb3 {
                min: Vec3::new(b.min.x, b.min.y, 0.0),
                max: Vec3::new(b.max.x, b.max.y, 0.0),
            }
        })
        .collect();
    let labels = groups_of_meeting(&boxes);
    let mut groups = std::collections::BTreeMap::<usize, Vec<usize>>::new();
    for (i, label) in labels.into_iter().enumerate() {
        groups.entry(label).or_default().push(i);
    }
    let mut deferred = Vec::new();
    let mut skipped = 0;
    for indices in groups.values() {
        let group: Vec<Region2> = indices
            .iter()
            .filter_map(|i| tools.get(*i).cloned())
            .collect();
        let attempt = || -> Result<(Vec<Region2>, Vec<Region2>)> {
            let Some((first, rest)) = group.split_first() else {
                return Ok((material.clone(), Vec::new()));
            };
            checked(
                group
                    .iter()
                    .map(convert::region2)
                    .collect::<Vec<_>>()
                    .iter(),
                EXTRUDE_TOLERANCE,
            )?;
            let joined = if rest.is_empty() {
                vec![first.clone()]
            } else {
                planar_regions_boolean(
                    std::slice::from_ref(first),
                    rest,
                    BooleanOp::Union,
                    EXTRUDE_TOLERANCE,
                )?
            };
            let interior = joined.iter().all(|opening| {
                material.iter().any(|r| {
                    loop_placement(&opening.outer, &r.outer, EXTRUDE_TOLERANCE)
                        == Some(LoopPlacement::Inside)
                })
            });
            if interior {
                return Ok((material.clone(), joined));
            }
            let mut cut = Vec::new();
            for region in &material {
                let touching: Vec<Region2> = joined
                    .iter()
                    .filter(|opening| {
                        bounds(&opening.outer)
                            .inflated(EXTRUDE_TOLERANCE)
                            .meets(&bounds(&region.outer))
                    })
                    .cloned()
                    .collect();
                if touching.is_empty() {
                    cut.push(region.clone());
                } else {
                    cut.extend(planar_regions_boolean(
                        std::slice::from_ref(region),
                        &touching,
                        BooleanOp::Subtract,
                        EXTRUDE_TOLERANCE,
                    )?);
                }
            }
            Ok((cut, Vec::new()))
        };
        match attempt() {
            Ok((cut, holes)) => {
                material = cut;
                deferred.extend(holes);
            }
            // A cancelled or exhausted run stops here; only a group the boolean refuses is
            // left closed and counted.
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => {
                skipped += 1;
                deferred.extend(
                    indices
                        .iter()
                        .filter(|i| originals.get(**i) == Some(&true))
                        .filter_map(|i| tools.get(*i).cloned()),
                );
            }
        }
    }
    // An opening's inner loops retain islands of material. Place all those islands first,
    // so another opening inside one attaches to that island rather than becoming a nested
    // hole of the surrounding board region.
    material.extend(
        deferred
            .iter()
            .flat_map(|opening| opening.holes.iter())
            .map(|hole| Region2 {
                outer: hole.ccw(),
                holes: Vec::new(),
            }),
    );
    for opening in deferred {
        let owner = material
            .iter()
            .enumerate()
            .filter(|(_, region)| {
                loop_placement(&opening.outer, &region.outer, EXTRUDE_TOLERANCE)
                    == Some(LoopPlacement::Inside)
            })
            .min_by(|(_, a), (_, b)| {
                a.outer
                    .signed_area()
                    .abs()
                    .total_cmp(&b.outer.signed_area().abs())
            })
            .map(|(i, _)| i);
        if let Some(region) = owner.and_then(|i| material.get_mut(i)) {
            region.holes.push(opening.outer.ccw().reversed());
        }
    }
    Ok((material, skipped))
}

/// A call's own refusal, else its value, as a kernel call answers inside [`run`].
struct Out<T>(std::result::Result<T, Error>);

impl<T> Answer for Out<T> {
    fn refusal(&self) -> Option<Error> {
        self.0.as_ref().err().cloned()
    }
}

/// The frame the planar booleans work in: the regions' own coordinates.
fn regions_frame() -> Frame {
    convert::plane(&Plane::XY)
}

fn op2(op: BooleanOp) -> Boolean2d {
    match op {
        BooleanOp::Union => Boolean2d::Union,
        BooleanOp::Subtract => Boolean2d::Difference,
        BooleanOp::Intersect => Boolean2d::Intersection,
    }
}

/// A temporary sheet and, when requested, complete original-boundary tokens
/// for its actual kernel edges.
struct WorkingSheet {
    body: Brep,
    sources: Option<EdgeSources>,
}

impl WorkingSheet {
    fn plain(body: Brep) -> Self {
        Self {
            body,
            sources: None,
        }
    }
}

/// The one 2D-boolean recipe for both tracked and geometry-only sheets.
fn combine_working(
    k: &mut Kernel,
    a: WorkingSheet,
    b: WorkingSheet,
    op: BooleanOp,
    history: &mut BoundaryHistory,
) -> solidcore::Result<Option<WorkingSheet>> {
    let (outcome, sources) = match (a.sources, b.sources) {
        (Some(first), Some(second)) => {
            let (outcome, sources) =
                boolean_2d_with_edge_history(k, a.body, b.body, op2(op), &first, &second, history)?;
            (outcome, Some(sources))
        }
        _ => (boolean_2d(k, a.body, b.body, op2(op))?, None),
    };
    Ok(match outcome {
        Boolean2dOutcome::Result(body) if !body.face_list().is_empty() => {
            Some(WorkingSheet { body, sources })
        }
        Boolean2dOutcome::Result(_) | Boolean2dOutcome::Unassigned { .. } => None,
    })
}

/// Sheets united in the original balanced rounds, retaining the same refusal.
fn united_working(
    k: &mut Kernel,
    mut sheets: Vec<WorkingSheet>,
    history: &mut BoundaryHistory,
) -> solidcore::Result<std::result::Result<Option<WorkingSheet>, Error>> {
    while sheets.len() > 1 {
        let mut next = Vec::new();
        let mut iter = sheets.into_iter();
        while let Some(a) = iter.next() {
            next.push(match iter.next() {
                Some(b) => match combine_working(k, a, b, BooleanOp::Union, history)? {
                    Some(u) => u,
                    None => return Ok(Err(Error::Unsupported("a union of planar faces is empty"))),
                },
                None => a,
            });
        }
        sheets = next;
    }
    Ok(Ok(sheets.pop()))
}

/// Every curve is bound to its actual edge by p8's construction map, not edge order.
fn faces_working(
    k: &mut Kernel,
    loops: &[sheet::LoopWithData<Option<usize>>],
    tracked: bool,
    history: &mut BoundaryHistory,
) -> solidcore::Result<Vec<WorkingSheet>> {
    loops
        .iter()
        .map(|lp| face_working(k, std::slice::from_ref(lp), tracked, history))
        .collect()
}

/// The planar faces the face maker bounds by all of `loops` at once (nested loops are
/// voids), with their curves' sources when `tracked`.
fn face_working(
    k: &mut Kernel,
    loops: &[sheet::LoopWithData<Option<usize>>],
    tracked: bool,
    history: &mut BoundaryHistory,
) -> solidcore::Result<WorkingSheet> {
    let f = regions_frame();
    let curves = loops
        .iter()
        .flat_map(|lp| &lp.boundary.segs)
        .map(|s| kp::curve_on_frame(k, &f, 0.0, s))
        .collect::<solidcore::Result<Vec<_>>>()?;
    if !tracked {
        return create_planar_faces(k, &curves).map(WorkingSheet::plain);
    }
    let data: Vec<Option<usize>> = loops
        .iter()
        .flat_map(|lp| lp.data.iter().copied())
        .collect();
    let (body, edges) = create_planar_faces_with_edges(k, &curves)?;
    let mut sources = EdgeSources::new();
    for (edge, curve) in edges {
        let value = data
            .get(curve)
            .copied()
            .flatten()
            .and_then(|id| history.original(id));
        // The constructor maps production slots. A repeated edge from distinct
        // slots has every source, while an unknown slot remains unknown.
        match sources.get(&edge) {
            Some(Some(old)) => {
                let merged = history.united(Some(old.clone()), value);
                sources.insert(edge, merged);
            }
            Some(None) => {}
            None => {
                sources.insert(edge, value);
            }
        }
    }
    for edge in solidcore::topology::brep::p1::edges(&body, None)? {
        sources.entry(edge).or_insert(None);
    }
    Ok(WorkingSheet {
        body,
        sources: Some(sources),
    })
}

/// How far apart (mm) the loops of one region must be proved for its face to be made
/// from all of them at once: ten times the tolerance the face maker joins curves within.
const LOOPS_APART: f64 = 0.1;

/// The faces of `loops` made at once, when the face maker made `faces` of them; else
/// `None`, the booleans to decide (a face the maker refuses they may still make).
fn made_at_once(
    k: &mut Kernel,
    loops: &[sheet::LoopWithData<Option<usize>>],
    faces: usize,
    tracked: bool,
    history: &mut BoundaryHistory,
) -> Option<WorkingSheet> {
    let sheet = face_working(k, loops, tracked, history).ok()?;
    (sheet.body.face_list().len() == faces).then_some(sheet)
}

/// The material loop less those of its holes proved apart, made as one face, and the
/// other holes: each such hole's box clear of every other hole's and of each segment of
/// the material loop by [`LOOPS_APART`], and a point of it held by the material loop.
/// Nothing the booleans would do changes those loops (no two meet, each lies in the
/// material), and the face maker nests them itself: one face, where uniting the holes and
/// subtracting them took a boolean for every hole, each over all the holes so far. The
/// material less the other holes is the face less them. `None` where fewer than two holes
/// are proved apart, or the face maker made other than one face: the booleans decide.
fn apart_face_working<'a>(
    k: &mut Kernel,
    loops: &'a sheet::RegionLoopsWithData<Option<usize>>,
    tracked: bool,
    history: &mut BoundaryHistory,
) -> Option<(WorkingSheet, Vec<&'a sheet::LoopWithData<Option<usize>>>)> {
    let [material] = loops.material.as_slice() else {
        return None;
    };
    let holes: Vec<&kp::Loop2> = loops.holes.iter().map(|h| &h.boundary).collect();
    let clear = sheet::holes_apart(&material.boundary, &holes, LOOPS_APART)?;
    let (mut apart, mut rest) = (Vec::new(), Vec::new());
    for (hole, clear) in loops.holes.iter().zip(clear) {
        if clear {
            apart.push(hole);
        } else {
            rest.push(hole);
        }
    }
    if apart.len() < 2 {
        return None;
    }
    let all: Vec<sheet::LoopWithData<Option<usize>>> =
        std::iter::once(material).chain(apart).cloned().collect();
    Some((made_at_once(k, &all, 1, tracked, history)?, rest))
}

/// Those of `regions` of one loop each that are proved apart from all the others (see
/// [`sheet::loops_apart`]) made at once, and the places of the others: the face maker makes
/// each its own face, where uniting them took a boolean for every region, each over all
/// the regions so far (a panel's holes, read as regions). `None` where fewer than two are
/// proved apart: the booleans decide.
fn apart_regions_working(
    k: &mut Kernel,
    regions: &[sheet::RegionLoopsWithData<Option<usize>>],
    tracked: bool,
    history: &mut BoundaryHistory,
) -> Option<(WorkingSheet, Vec<usize>)> {
    fn single(
        r: &sheet::RegionLoopsWithData<Option<usize>>,
    ) -> Option<&sheet::LoopWithData<Option<usize>>> {
        match (r.material.as_slice(), r.holes.is_empty()) {
            ([one], true) => Some(one),
            _ => None,
        }
    }
    // Every region one loop, or the booleans decide.
    let loops: Vec<&kp::Loop2> = regions
        .iter()
        .map(|r| single(r).map(|l| &l.boundary))
        .collect::<Option<_>>()?;
    let free = sheet::loops_apart(&loops, LOOPS_APART)?;
    let mut apart = Vec::new();
    let mut rest = Vec::new();
    for (i, (region, free)) in regions.iter().zip(free).enumerate() {
        match single(region) {
            Some(lp) if free => apart.push(lp.clone()),
            _ => rest.push(i),
        }
    }
    if apart.len() < 2 {
        return None;
    }
    let faces = apart.len();
    Some((made_at_once(k, &apart, faces, tracked, history)?, rest))
}

/// Each region's material united less its holes, then the regions united. The
/// normalization and boolean order are shared with the geometry-only recipe. Loops proved
/// apart are made at once instead ([`apart_face_working`], [`apart_regions_working`]).
fn sheet_of_working(
    k: &mut Kernel,
    regions: &[kp::Region2],
    tol: f64,
    origins: Option<&[sheet::RegionWithData<usize>]>,
    history: &mut BoundaryHistory,
    span: &mut sheet::AreaSpan,
) -> solidcore::Result<std::result::Result<WorkingSheet, Error>> {
    let tracked = origins.is_some();
    let mut all_loops = Vec::with_capacity(regions.len());
    for (index, region) in regions.iter().enumerate() {
        let source = origins.and_then(|all| all.get(index));
        let outer: Vec<Option<usize>> = match source {
            Some(source) => source.outer.iter().copied().map(Some).collect(),
            None => region.outer.segs.iter().map(|_| None).collect(),
        };
        let holes: Vec<Vec<Option<usize>>> = match source {
            Some(source) => source
                .holes
                .iter()
                .map(|h| h.iter().copied().map(Some).collect())
                .collect(),
            None => region
                .holes
                .iter()
                .map(|h| h.segs.iter().map(|_| None).collect())
                .collect(),
        };
        let mut loops = sheet::region_loops_with_data(region, &outer, &holes, tol)?;
        for lp in loops.material.iter_mut().chain(&mut loops.holes) {
            sheet::close_short_steps(lp, Tolerances::default().zone_tol_3d);
        }
        span.add(&loops)?;
        all_loops.push(loops);
    }
    let mut sheets = Vec::new();
    let rest: Vec<usize> = match apart_regions_working(k, &all_loops, tracked, history) {
        Some((sheet, rest)) => {
            sheets.push(sheet);
            rest
        }
        None => (0..all_loops.len()).collect(),
    };
    for loops in rest.iter().filter_map(|&i| all_loops.get(i)) {
        let (material, holes) = if let Some((face, rest)) =
            apart_face_working(k, loops, tracked, history)
        {
            let rest: Vec<sheet::LoopWithData<Option<usize>>> = rest.into_iter().cloned().collect();
            (face, faces_working(k, &rest, tracked, history)?)
        } else {
            let material = faces_working(k, &loops.material, tracked, history)?;
            let Some(material) = (match united_working(k, material, history)? {
                Ok(m) => m,
                Err(e) => return Ok(Err(e)),
            }) else {
                continue;
            };
            (material, faces_working(k, &loops.holes, tracked, history)?)
        };
        sheets.push(match united_working(k, holes, history)? {
            Ok(Some(holes)) => {
                match combine_working(k, material, holes, BooleanOp::Subtract, history)? {
                    Some(s) => s,
                    None => return Ok(Err(Error::Unsupported("the holes take all the material"))),
                }
            }
            Ok(None) => material,
            Err(e) => return Ok(Err(e)),
        });
    }
    Ok(match united_working(k, sheets, history)? {
        Ok(Some(s)) => Ok(s),
        Ok(None) => Err(Error::Empty),
        Err(e) => Err(e),
    })
}

fn sheet_of(
    k: &mut Kernel,
    regions: &[kp::Region2],
    tol: f64,
) -> solidcore::Result<std::result::Result<Brep, Error>> {
    let mut history = BoundaryHistory::untracked();
    let mut span = sheet::AreaSpan::default();
    Ok(sheet_of_working(k, regions, tol, None, &mut history, &mut span)?.map(|s| s.body))
}

/// The profile check's refusal as the call's, at the zone tolerance of the session's kernel,
/// which builds the profile: the kernel's default, since ops offers no way to change its
/// tolerances ([`crate::session`]), so the check accepts exactly the arcs the build makes.
fn checked<'a>(
    regions: impl Iterator<Item = &'a kp::Region2>,
    tol: f64,
) -> std::result::Result<(), Error> {
    kp::check_regions(regions, tol, Tolerances::default().zone_tol_3d).map_err(Error::Profile)
}

/// The boolean of planar regions bounded by lines, circular arcs and free-form segments, exact:
/// every boundary of the result is a piece of a boundary of `a` or `b`, cut where it crosses the
/// other. Disjoint results and retained islands are separate regions. `tolerance` (mm,
/// [`MIN_TOLERANCE`] to [`MAX_TOLERANCE`]) is how far apart a loop's segments may end and still
/// close it.
///
/// # Errors
/// [`Error::Argument`] for a tolerance out of range; [`Error::Profile`] for a profile the kernel
/// refuses; [`Error::Unsupported`] for a sheet the kernel cannot read back exactly, or a result
/// whose area no boolean of these regions can have; the kernel's error.
pub fn planar_regions_boolean(
    a: &[Region2],
    b: &[Region2],
    op: BooleanOp,
    tolerance: f64,
) -> Result<Vec<Region2>> {
    planar_regions_boolean_impl(a, b, op, tolerance, false)
        .map(|regions| regions.into_iter().map(|r| r.region).collect())
}

/// The same planar boolean and complete source-boundary sets, aligned with every
/// output segment after canonical ordering. Indices name the exact input arrays.
/// None means unknown; no partial set is reported as complete.
///
/// # Errors
/// The same profile, tolerance and kernel errors as the geometry-only operation.
pub fn planar_regions_boolean_with_history(
    a: &[Region2],
    b: &[Region2],
    op: BooleanOp,
    tolerance: f64,
) -> Result<Vec<RegionWithHistory>> {
    planar_regions_boolean_impl(a, b, op, tolerance, true)
}

fn planar_regions_boolean_impl(
    a: &[Region2],
    b: &[Region2],
    op: BooleanOp,
    tolerance: f64,
    track_history: bool,
) -> Result<Vec<RegionWithHistory>> {
    if !(tolerance.is_finite() && (MIN_TOLERANCE..=MAX_TOLERANCE).contains(&tolerance)) {
        return Err(Error::Argument);
    }
    let (ka, kb): (Vec<_>, Vec<_>) = (
        a.iter().map(convert::region2).collect(),
        b.iter().map(convert::region2).collect(),
    );
    checked(ka.iter().chain(&kb), tolerance)?;
    // Count actual segments without allocating metadata. The profile check also
    // bounds them by MAX_SEGMENTS. If tracing cannot fit its existing read-work
    // allowance, the same geometry operation continues with unknown history.
    let track_history = track_history
        && ka
            .iter()
            .chain(&kb)
            .flat_map(kp::Region2::loops)
            .try_fold(sheet::READ_WORK, |remaining, lp| {
                remaining.checked_sub(lp.segs.len())
            })
            .is_some();
    let identity = |regions: &[Region2], operand| {
        regions
            .iter()
            .enumerate()
            .map(|(region, r)| {
                let one = |loop_kind, count| {
                    (0..count)
                        .map(|segment| {
                            track_history.then(|| {
                                vec![InputBoundary {
                                    operand,
                                    region,
                                    loop_kind,
                                    segment,
                                    whole: true,
                                }]
                            })
                        })
                        .collect()
                };
                RegionWithHistory {
                    region: r.clone(),
                    outer: one(BoundaryLoop::Outer, r.outer.segs.len()),
                    holes: r
                        .holes
                        .iter()
                        .enumerate()
                        .map(|(h, lp)| one(BoundaryLoop::Hole(h), lp.segs.len()))
                        .collect(),
                }
            })
            .collect()
    };
    match (a.is_empty(), b.is_empty(), op) {
        (true, _, BooleanOp::Union) => return Ok(identity(b, 1)),
        (true, _, _) | (false, true, BooleanOp::Intersect) => return Ok(Vec::new()),
        (false, true, _) => return Ok(identity(a, 0)),
        _ => {}
    }
    let mut tokens: Vec<InputBoundary> = Vec::new();
    let mut keyed = |regions: &[kp::Region2], operand| {
        regions
            .iter()
            .enumerate()
            .map(|(region, r)| {
                let mut one = |loop_kind, count| {
                    (0..count)
                        .map(|segment| {
                            let id = tokens.len();
                            tokens.push(InputBoundary {
                                operand,
                                region,
                                loop_kind,
                                segment,
                                whole: true,
                            });
                            id
                        })
                        .collect()
                };
                sheet::RegionWithData {
                    region: r.clone(),
                    outer: one(BoundaryLoop::Outer, r.outer.segs.len()),
                    holes: r
                        .holes
                        .iter()
                        .enumerate()
                        .map(|(h, lp)| one(BoundaryLoop::Hole(h), lp.segs.len()))
                        .collect(),
                }
            })
            .collect::<Vec<_>>()
    };
    let oa = track_history.then(|| keyed(&ka, 0));
    let ob = track_history.then(|| keyed(&kb, 1));
    let mut history = if track_history {
        BoundaryHistory::default()
    } else {
        BoundaryHistory::untracked()
    };
    let out = run("planar_regions_boolean", |k| {
        let (mut la, mut lb) = (sheet::AreaSpan::default(), sheet::AreaSpan::default());
        let lost = Error::Unsupported("a planar boolean that lost a face or kept one whole");
        let sa = match sheet_of_working(k, &ka, tolerance, oa.as_deref(), &mut history, &mut la)? {
            Ok(s) => s,
            Err(e) => return Ok(Out(Err(e))),
        };
        let sb = match sheet_of_working(k, &kb, tolerance, ob.as_deref(), &mut history, &mut lb)? {
            Ok(s) => s,
            Err(e) => return Ok(Out(Err(e))),
        };
        let Some(r) = combine_working(k, sa, sb, op, &mut history)? else {
            if !sheet::AreaSpan::allows(&la, &lb, op2(op), 0.0) {
                return Ok(Out(Err(lost)));
            }
            return Ok(Out(Ok((Vec::new(), None))));
        };
        // Carry only actual edge IDs through loop splits and ordering. Expand
        // source vectors once afterwards under the existing sheet read budget.
        let read = sheet::sheet_regions_with_data(
            k,
            &r.body,
            &regions_frame(),
            tolerance,
            |edge, whole| (edge, whole),
        )?;
        let area = read
            .regions
            .iter()
            .map(|r| Ok(r.region.signed_area()?.value))
            .sum::<solidcore::Result<f64>>()?;
        if !sheet::AreaSpan::allows(&la, &lb, op2(op), area) {
            return Ok(Out(Err(lost)));
        }
        Ok(Out(Ok((read.regions, r.sources))))
    })?;
    let (regions, sources) = out.0?;
    let mut remaining = sheet::READ_WORK;
    let mut origins = |(edge, whole): (EdgeId, bool)| -> Option<Vec<InputBoundary>> {
        let certificate = sources.as_ref()?.get(&edge)?.as_ref()?;
        let values = history.sources(certificate)?;
        if !whole && values.len() != 1 {
            return None;
        }
        remaining = remaining.checked_sub(values.len())?;
        let mut values = values
            .iter()
            .map(|source| {
                tokens.get(source.input).copied().map(|mut origin| {
                    origin.whole &= source.whole && whole;
                    origin
                })
            })
            .collect::<Option<Vec<_>>>()?;
        if values.is_empty() {
            return None;
        }
        values.sort_unstable();
        values.dedup();
        Some(values)
    };
    Ok(regions
        .into_iter()
        .map(|r| RegionWithHistory {
            region: convert::record_region2(&r.region),
            outer: r.outer.into_iter().map(&mut origins).collect(),
            holes: r
                .holes
                .into_iter()
                .map(|h| h.into_iter().map(&mut origins).collect())
                .collect(),
        })
        .collect())
}

/// Normalized planar material extruded as one body, keeping every disjoint region and its
/// holes: the regions united in the plane first (overlapping ones merge), pieces of the union
/// that touch refused, each region extruded from `start` to `end` above `plane`
/// ([`extrude::extrude_region`]) and the solids joined ([`union_all`]).
///
/// # Errors
/// [`Error::Argument`] for no regions; [`Error::Profile`] for a profile the kernel refuses;
/// [`Error::Unsupported`] for pieces that touch, or a sheet not read back exactly;
/// [`Error::Empty`] when no material is left; the kernel's error.
pub fn extrude_planar_regions(
    plane: &Plane,
    regions: &[Region2],
    start: f64,
    end: f64,
) -> Result<Body> {
    if regions.is_empty() {
        return Err(Error::Argument);
    }
    let kr: Vec<_> = regions.iter().map(convert::region2).collect();
    checked(kr.iter(), EXTRUDE_TOLERANCE)?;
    let target = convert::plane(plane);
    let pieces = run("extrude_planar_regions", |k| {
        let union = match sheet_of(k, &kr, EXTRUDE_TOLERANCE)? {
            Ok(s) => s,
            Err(e) => return Ok(Out(Err(e))),
        };
        let read = sheet::sheet_regions(k, &union, &regions_frame(), EXTRUDE_TOLERANCE)?;
        if read.touching {
            return Ok(Out(Err(Error::Unsupported(
                "planar material pieces touch at a boundary",
            ))));
        }
        if read.regions.is_empty() {
            return Ok(Out(Err(Error::Empty)));
        }
        let mut solids = Vec::new();
        for r in &read.regions {
            let b = extrude::extrude_region(k, &target, r, start, end)?;
            match finish(k, b, Expect::SOLID)? {
                Ok(body) => solids.push(body),
                Err(e) => return Ok(Out(Err(e))),
            }
        }
        Ok(Out(Ok(solids)))
    })?;
    union_all_with(
        pieces.0?.into_iter().map(Body::new).collect(),
        Contract::Proved,
    )
}

/// The solid of the kernel's `region` in `frame`'s coordinates between the levels `[lo, hi]`
/// ([`extrude::extrude_region`]).
///
/// # Errors
/// The kernel's errors from the extrusion; [`Error::Empty`], [`Error::NotSolid`].
pub(crate) fn extrude_in_frame(
    frame: &Frame,
    region: &kp::Region2,
    [lo, hi]: [f64; 2],
) -> Result<Body> {
    let made = run("extrude_in_frame", |k| {
        let b = extrude::extrude_region(k, frame, region, lo, hi)?;
        Ok(Out(finish(k, b, Expect::SOLID)?))
    })?;
    made.0.map(Body::new)
}

/// [`extrude_in_frame`] of the record's `region` on `plane`, as it is: it is one simple region
/// already, so it is not united or read back first.
///
/// # Errors
/// As [`extrude_in_frame`].
pub(crate) fn extrude_section(plane: &Plane, region: &Region2, levels: [f64; 2]) -> Result<Body> {
    extrude_in_frame(&convert::plane(plane), &convert::region2(region), levels)
}

/// The region that `region`, without holes, passes through as it turns counter-clockwise by
/// `angle` about its plane's origin ([`solidcore::sweep::swept_volume::turned::outline`]);
/// `None` where the kernel does not show its outline.
pub(crate) fn outline_turned(region: &Region2, angle: f64, tolerance: f64) -> Option<Region2> {
    let mut turned = convert::region2(region);
    turned.outer.segs = solidcore::sweep::swept_volume::turned::outline(
        &turned.outer.segs,
        angle,
        tolerance.max(EXTRUDE_TOLERANCE),
    )?;
    Some(convert::record_region2(&turned))
}

/// A uniform prism along a plane's normal, as [`prism_section`] proves it.
#[derive(Clone, Debug, PartialEq)]
pub struct PrismSection {
    /// The level of its bottom cap above the plane.
    pub lo: f64,
    /// The level of its top cap (`lo < hi`).
    pub hi: f64,
    /// Its section, exact: lines and arcs, the outer loop counter-clockwise, the holes clockwise.
    pub region: Region2,
    /// How far the levels and section may be off the body's caps, including frame conversion.
    pub tolerance: f64,
    /// An enclosure of its volume.
    pub volume: Interval,
}

impl Answer for PrismSection {}

/// The uniform prism `body` is along `plane`'s normal, when the kernel proves it one on its
/// current geometry ([`measure::section`]): `None` when that is not proved.
///
/// # Errors
/// Those of the session.
pub fn prism_section(body: &Body, plane: &Plane) -> Result<Option<PrismSection>> {
    let f = convert::plane(plane);
    let s = read_body("prism_section", body, |k, b| Ok(measure::section(k, b, &f)))?;
    Ok(s.as_ref().map(record_section))
}

/// [`prism_section`], a drawn profile's arcs extruded read as walls too
/// ([`measure::section_extruded`]).
///
/// # Errors
/// Those of the session.
pub(crate) fn prism_section_extruded(body: &Body, plane: &Plane) -> Result<Option<PrismSection>> {
    let f = convert::plane(plane);
    let s = read_body("prism_section_extruded", body, |k, b| {
        Ok(measure::section_extruded(k, b, &f))
    })?;
    Ok(s.as_ref().map(record_section))
}

fn record_section(s: &measure::PrismSection) -> PrismSection {
    PrismSection {
        lo: s.lo,
        hi: s.hi,
        region: convert::record_region2(&s.region),
        tolerance: s.tolerance,
        volume: s.volume,
    }
}

/// Whether `a` and `b` are proved the same uniform prism ([`measure::equivalent`]): `None` when
/// that is not proved either way (never a copy granted).
///
/// # Errors
/// Those of the session.
pub fn prism_equivalent(a: &Body, b: &Body) -> Result<Option<bool>> {
    if std::ptr::eq(a, b) {
        return read_body("prism_equivalent", a, |k, g| {
            Ok(measure::equivalent(k, g, g))
        });
    }
    run_on("prism_equivalent", &[("a", a), ("b", b)], |k| {
        let (ga, gb) = Body::lock_pair(a, b);
        Ok(measure::equivalent(k, &ga, &gb))
    })
}

pub use solidcore_record::projection::{PlanarPiece, PlanarSpline};

/// Edges read in a plane, with the tolerance they were read to.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarEdges {
    /// How far a piece read as a line or arc may lie from its edge (mm).
    pub tolerance: Option<f64>,
    /// Each edge's pieces, `None` for one not read exactly in a plane parallel to the plane.
    pub pieces: Vec<Option<Vec<PlanarPiece>>>,
}

impl Answer for PlanarEdges {}

/// Record edges `edges` of `body` in `plane`'s coordinates, exactly ([`read::planar_edges`]):
/// lines, circular arcs, single free-form segments, and a free-form curve of several spans as the
/// one B-spline it is, for a sketch to project them.
///
/// # Errors
/// [`Error::Argument`] for an index past the edges; those of the session.
pub fn planar_edges(
    body: &Body,
    order: &Order,
    plane: &Plane,
    edges: &[usize],
) -> Result<PlanarEdges> {
    let ids = edges
        .iter()
        .map(|i| order::edge(order, *i))
        .collect::<Result<Vec<_>>>()?;
    let f = convert::plane(plane);
    read_body("planar_edges", body, |k, b| {
        let pieces = read::planar_edges(k, b, &f, &ids)
            .into_iter()
            .map(|e| {
                e.map(|ps| {
                    ps.into_iter()
                        .map(|p| match p {
                            read::PlanarPiece::Seg(s) => PlanarPiece::Seg(convert::record_seg2(&s)),
                            read::PlanarPiece::Spline(s) => PlanarPiece::Spline(PlanarSpline {
                                degree: s.degree,
                                knots: s.knots,
                                points: s.points.into_iter().map(convert::record_vec2).collect(),
                                weights: s.weights,
                            }),
                        })
                        .collect()
                })
            })
            .collect();
        Ok(PlanarEdges {
            tolerance: read::planar_edges_tolerance(b),
            pieces,
        })
    })
}

/// The signed area of the closed loop `lp`, positive running counter-clockwise, with a proved
/// bound on its rounding ([`kp::Loop2::signed_area`]). A loop left open at a join within its
/// tolerance counts the straight chord across the gap.
///
/// # Errors
///
/// The kernel's words for a malformed segment.
pub fn loop_area(lp: &Loop2) -> std::result::Result<kp::Area, String> {
    convert::loop2(lp).signed_area().map_err(|e| e.to_string())
}

/// The point a fraction `t` of the way along `seg`'s parameter (an arc's angle, a Bézier's own
/// parameter), exactly as the kernel evaluates it ([`kp::Seg2::point_at`]): a point that is no
/// number for a malformed segment.
#[must_use]
pub fn segment_point(seg: &Seg2, t: f64) -> Vec2 {
    convert::record_vec2(convert::seg2(seg).point_at(t))
}

/// The signed area of `region`, its loops' summed, with a proved bound on its rounding
/// ([`kp::Region2::signed_area`]).
///
/// # Errors
///
/// [`Error::Profile`] for a malformed segment.
pub fn region_area(region: &Region2) -> Result<kp::Area> {
    convert::region2(region)
        .signed_area()
        .map_err(|_| Error::Profile(ProfileRefusal::FreeForm))
}

/// The section loop a closed chain of nodes samples ([`solidcore::prism::fit::fit_loop`]): a
/// full circle where the nodes are one within `tolerance`, else the polygon of their corners,
/// each straight run joined within three times `epsilon`. For a mesh's cap boundary, which the
/// caller certifies against the mesh afterwards.
///
/// # Errors
/// [`Error::Status`] (input refused) past the straight-run join's work bound.
pub fn fitted_loop(points: &[Vec2], tolerance: f64, epsilon: f64) -> Result<Loop2> {
    let points: Vec<_> = points.iter().map(|p| convert::vec2(*p)).collect();
    Ok(
        match solidcore::prism::fit::fit_loop(&points, tolerance, epsilon)
            .map_err(crate::error::status)?
        {
            solidcore::prism::fit::FittedLoop::Circle { center, radius } => {
                Loop2::circle(convert::record_vec2(center), radius)
            }
            solidcore::prism::fit::FittedLoop::Polygon(corners) => Loop2::polygon(
                &corners
                    .into_iter()
                    .map(convert::record_vec2)
                    .collect::<Vec<_>>(),
            ),
        },
    )
}

/// Whether `lp` holds `p` by the even–odd rule, decided exactly ([`kp::Loop2::holds`]): `None`
/// when `p` is on the loop or within rounding of it.
#[must_use]
pub fn loop_holds(lp: &Loop2, p: Vec2) -> Option<bool> {
    convert::loop2(lp).holds(convert::vec2(p))
}

/// The certified lower bound of how far `region`'s outer loop reaches from `from` along the plane
/// direction `d`, taken exactly ([`solidcore::prism::reach::region_reach_lower`]: line ends, arc
/// supporting circles, free-form control hulls, outward rounding). `None` for a value that is not
/// finite, a conic whose weight is not finite and positive, or an empty loop.
#[must_use]
pub fn region_reach_lower(region: &Region2, from: Vec2, d: Vec2) -> Option<f64> {
    reach::region_reach_lower(
        &convert::region2(region),
        convert::vec2(from),
        Ivl::from(d.x),
        Ivl::from(d.y),
    )
}

/// [`region_reach_lower`] along the 3D direction `onto` as seen in the region's plane, whose axes
/// are `x` and `y` ([`solidcore::prism::reach::projected_direction`]: each dot product enclosed
/// with outward rounding).
#[must_use]
pub fn region_reach_lower_projected(
    region: &Region2,
    from: Vec2,
    x: [f64; 3],
    y: [f64; 3],
    onto: [f64; 3],
) -> Option<f64> {
    let v = |a: [f64; 3]| solidcore::math::Vec3::new(a[0], a[1], a[2]);
    let (dx, dy) = reach::projected_direction(v(x), v(y), v(onto));
    reach::region_reach_lower(&convert::region2(region), convert::vec2(from), dx, dy)
}

/// How far `region` reaches along the unit `d`, as its least and greatest coordinates along
/// it, each within `eps` ([`kp::Region2::extent_along`]). `None` for a `d` that is not finite
/// and of unit length, an `eps` that is not finite and positive, an empty or malformed loop,
/// or a span that will not tighten.
#[must_use]
pub fn region_extent_along(region: &Region2, d: Vec2, eps: f64) -> Option<(f64, f64)> {
    convert::region2(region).extent_along(convert::vec2(d), eps)
}

/// How far `region` reaches behind the point `p` against the unit `d`: `d · p` less its least
/// coordinate along `d` ([`region_extent_along`], within `eps`; [`kp::Region2::reach_behind`]).
/// `None` where [`region_extent_along`] is, or for a `p` that is not finite.
#[must_use]
pub fn region_reach_behind(region: &Region2, p: Vec2, d: Vec2, eps: f64) -> Option<f64> {
    convert::region2(region).reach_behind(convert::vec2(p), convert::vec2(d), eps)
}

/// Where a point lies against a planar region ([`region_place`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionPlace {
    /// In the material: inside the outer loop and outside every hole.
    Inside,
    /// Outside the outer loop, or inside a hole.
    Outside,
    /// On a loop of the region, or within rounding of it, where inside and outside cannot be
    /// told apart.
    Boundary,
}

/// Where `p` lies against `region`, decided exactly by each loop's even–odd test
/// ([`kp::Loop2::holds`]): inside the outer loop and in no hole is [`RegionPlace::Inside`]; on or
/// within rounding of any loop the test reaches is [`RegionPlace::Boundary`].
///
/// # Errors
/// [`Error::Argument`] for a point that is not finite; [`Error::Profile`] for a malformed
/// segment.
pub fn region_place(region: &Region2, p: Vec2) -> Result<RegionPlace> {
    if !(p.x.is_finite() && p.y.is_finite()) {
        return Err(Error::Argument);
    }
    let k = convert::region2(region);
    // A malformed segment would read as undecided below: refuse it as the area does.
    k.signed_area()
        .map_err(|_| Error::Profile(ProfileRefusal::FreeForm))?;
    let at = convert::vec2(p);
    match k.outer.holds(at) {
        None => return Ok(RegionPlace::Boundary),
        Some(false) => return Ok(RegionPlace::Outside),
        Some(true) => {}
    }
    for hole in &k.holes {
        match hole.holds(at) {
            None => return Ok(RegionPlace::Boundary),
            Some(true) => return Ok(RegionPlace::Outside),
            Some(false) => {}
        }
    }
    Ok(RegionPlace::Inside)
}

/// How far `p` is from `seg`, exactly, for a line or a circular arc ([`kp::Seg2::distance_to`]):
/// the foot clamped to a line's ends; on an arc the radial distance where `p` is within its angles,
/// else the distance to the nearer end. `None` for a free-form segment or a point that is no number.
#[must_use]
pub fn segment_distance(seg: &Seg2, p: Vec2) -> Option<f64> {
    convert::seg2(seg).distance_to(convert::vec2(p))
}

/// The points where the lines or circles carrying `a` and `b` cross
/// ([`solidcore::prism::placement::crossings`]): none for parallel lines or circles that miss,
/// two for a line through a circle or two circles that meet in two places.
#[must_use]
pub fn segment_crossings(a: &Seg2, b: &Seg2) -> Vec<Vec2> {
    solidcore::prism::placement::crossings(&convert::seg2(a), &convert::seg2(b))
        .into_iter()
        .map(|c| Vec2::new(c.x, c.y))
        .collect()
}

/// The least distance between the closed loops `a` and `b` (in one frame), zero where they cross
/// or touch within `tol` ([`kp::Loop2::nearest`]). `None` where the kernel does not decide: a
/// loop of other than lines and arcs, an empty or oversized loop, or a `tol` that is not
/// positive and finite.
#[must_use]
pub fn loop_distance(a: &Loop2, b: &Loop2, tol: f64) -> Option<f64> {
    convert::loop2(a).nearest(&convert::loop2(b), tol)
}

/// Whether the circles `a` and `b` (centre and radius) are one hole: their centres and their radii
/// each less than `tol` apart ([`solidcore::prism::circles::same_circle`]).
#[must_use]
pub fn same_circle(a: (Vec2, f64), b: (Vec2, f64), tol: f64) -> bool {
    solidcore::prism::circles::same_circle(
        (convert::vec2(a.0), a.1),
        (convert::vec2(b.0), b.1),
        tol,
    )
}

/// Where a note `height` high stands to name the circle `at` (centre and radius), level with its
/// centre and clear of its rim on the right: its lower left corner
/// ([`solidcore::prism::circles::note_beside`]).
#[must_use]
pub fn note_beside(at: (Vec2, f64), height: f64) -> Vec2 {
    convert::record_vec2(solidcore::prism::circles::note_beside(
        (convert::vec2(at.0), at.1),
        height,
    ))
}

/// Counter-clockwise angle between two planar rays, in radians modulo one turn.
/// Equal rays give zero. Nonfinite and zero rays have no angle.
#[must_use]
pub fn counterclockwise_sweep(center: Vec2, start: Vec2, end: Vec2) -> Option<f64> {
    kp::counterclockwise_sweep(
        convert::vec2(center),
        convert::vec2(start),
        convert::vec2(end),
    )
}

/// The directed parameter interval of a recognized ellipse arc, in the input plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EllipseArc {
    /// The centre in the input plane.
    pub center: Vec2,
    /// The directed major semiaxis.
    pub major: Vec2,
    /// The positive minor-to-major axis ratio.
    pub ratio: f64,
    /// The starting parameter in radians.
    pub start: f64,
    /// The ending parameter in radians, retaining direction.
    pub end: f64,
}

/// Recognize the supporting ellipse of the given rational quadratic, or refuse.
pub fn conic_ellipse(a: Vec2, apex: Vec2, b: Vec2, w: f64) -> Option<EllipseArc> {
    let arc = solidcore::prism::recognition::conic_ellipse(
        convert::vec2(a),
        convert::vec2(apex),
        convert::vec2(b),
        w,
    )?;
    Some(EllipseArc {
        center: convert::record_vec2(arc.center),
        major: convert::record_vec2(arc.major),
        ratio: arc.ratio,
        start: arc.start,
        end: arc.end,
    })
}

/// Whether a piece of a planar curve within the reading tolerance of its chord is read as the
/// arc it is proved on before that line ([`read::arc_before_line`]): `spans` its Bézier spans
/// (`[x w, y w, w]` in the plane), `zone` the model's zone tolerance
/// ([`crate::sweep::zone_tolerance`]).
#[must_use]
pub fn arc_before_line(spans: &[Vec<[f64; 3]>], zone: f64) -> bool {
    read::arc_before_line(spans, zone)
}

/// Recognize one directed turn of arcs with the same stored support.
pub fn loop_circle(lp: &Loop2) -> Option<(Vec2, f64)> {
    if lp.segs.len() > 200_000 {
        return None;
    }
    let (center, radius) = solidcore::prism::recognition::loop_circle(&convert::loop2(lp))?;
    Some((convert::record_vec2(center), radius))
}

/// Recognize one ellipse turn without changing any input control point.
pub fn loop_ellipse(lp: &Loop2) -> Option<(Vec2, Vec2, f64)> {
    if lp.segs.len() > 200_000 {
        return None;
    }
    let (center, major, ratio) = solidcore::prism::recognition::loop_ellipse(&convert::loop2(lp))?;
    Some((
        convert::record_vec2(center),
        convert::record_vec2(major),
        ratio,
    ))
}

/// Read the signed single winding of ordered points already admitted on one round wall.
pub fn certified_round_wall_turn(points: &[Vec2], center: Vec2) -> Option<f64> {
    if points.len() > 200_000 {
        return None;
    }
    solidcore::prism::recognition::certified_round_wall_turn(
        &points
            .iter()
            .copied()
            .map(convert::vec2)
            .collect::<Vec<_>>(),
        convert::vec2(center),
    )
}

/// Where `lp` lies against `other` (both in one plane's coordinates), loops within `tol` of each
/// other counting as meeting ([`kp::Loop2::placement`]): clear inside,
/// clear outside, along it everywhere, or meeting it in places only. `None` for loops of other
/// than lines and arcs, or a placement the kernel cannot decide.
#[must_use]
pub fn loop_placement(lp: &Loop2, other: &Loop2, tol: f64) -> Option<LoopPlacement> {
    convert::loop2(lp).placement(&convert::loop2(other), tol)
}

/// Whether each of the closed `loops` (in one plane's coordinates, of any curves) lies inside the
/// next, or each holds the next, farther than `tol` apart
/// ([`solidcore::prism::placement::nesting`]); else the first place where that ends. `None`
/// where a pair is not decided.
#[must_use]
pub fn loop_nesting(loops: &[Loop2], tol: f64) -> Option<Nesting> {
    let loops: Vec<_> = loops.iter().map(convert::loop2).collect();
    solidcore::prism::placement::nesting(&loops, tol)
}

/// Whether the closed loop `lp` (in one plane's coordinates) crosses or touches itself anywhere
/// but where its neighbouring pieces join, pieces within `tol` of each other counting as meeting
/// ([`kp::loop_crosses`]): what a loop moved past a neck does
/// (`solidcraft_feature_sheet_metal::ops::offset_closed_contour`). `None` for a loop with a segment other than a
/// line or an arc, or a `tol` that is not positive and finite.
#[must_use]
pub fn loop_crosses_itself(lp: &Loop2, tol: f64) -> Option<bool> {
    let lp = convert::loop2(lp);
    (tol.is_finite() && tol > 0.0 && lp.segs.iter().all(kp::Seg2::is_line_or_arc))
        .then(|| kp::loop_crosses(&lp.segs, &[], tol))
}

/// Positive and negative wing `(start, end)` intervals for a symmetric-offset extrude.
#[must_use]
pub fn symmetric_offset_intervals(gap: f64, half: f64) -> [(f64, f64); 2] {
    extrude::symmetric_offset_intervals(gap, half)
}

/// Probe points along both wings of a symmetric-offset extrude for auto-operation detection.
#[must_use]
pub fn symmetric_offset_probe_points(
    base: Vec3,
    n: Vec3,
    start: f64,
    d: f64,
    near_limit: f64,
) -> [Vec3; 4] {
    extrude::symmetric_offset_probe_points(
        [base.x, base.y, base.z],
        [n.x, n.y, n.z],
        start,
        d,
        near_limit,
    )
    .map(|[x, y, z]| Vec3::new(x, y, z))
}

/// Where the line along `sketch`'s normal through `point` meets `plane`, as a level along that
/// normal from `sketch`'s origin ([`extrude::level_on_plane`]): an extrude's end on a flat face
/// at a slant to it.
///
/// # Errors
///
/// [`Error::Refused`] for a plane along the normal or a level that is not finite.
pub fn level_on_plane(sketch: &Plane, point: Vec3, plane: &Plane) -> Result<f64> {
    extrude::level_on_plane(
        &convert::plane(sketch),
        convert::vec3(point),
        &convert::plane(plane),
    )
    .map_err(crate::error::status)
}

/// A point on each half of `plane` either side of the axis through `origin` along `axis`
/// ([`extrude::half_planes_about`]): where a revolve To the plane can end.
///
/// # Errors
///
/// [`Error::Refused`] for an axis or a plane with no direction, or a plane that does not hold
/// the axis.
pub fn half_planes_about(origin: Vec3, axis: Vec3, plane: &Plane) -> Result<[Vec3; 2]> {
    extrude::half_planes_about(
        convert::vec3(origin),
        convert::vec3(axis),
        &convert::plane(plane),
    )
    .map(|halves| halves.map(convert::record_vec3))
    .map_err(crate::error::status)
}

/// The least and the most level of `plane` above `sketch` over the outer loops of `regions`
/// ([`extrude::plane_rise`]): how far a flat face at a slant to an extrude rises across its
/// profiles.
///
/// # Errors
///
/// [`Error::Refused`] for a plane along the normal, no outer segment or a malformed segment;
/// [`Error::Status`] for a free-form piece whose search does not settle.
pub fn plane_rise(sketch: &Plane, plane: &Plane, regions: &[Region2]) -> Result<(f64, f64)> {
    let regions: Vec<_> = regions.iter().map(convert::region2).collect();
    extrude::plane_rise(&convert::plane(sketch), &convert::plane(plane), &regions)
        .map_err(crate::error::status)
}

/// The least and the most of `to`'s level above `sketch` less `from`'s over the outer loops of
/// `regions` ([`extrude::plane_gap`]): the gap an extrude From one flat face To another runs
/// across its profiles.
///
/// # Errors
///
/// As [`plane_rise`].
pub fn plane_gap(
    sketch: &Plane,
    from: &Plane,
    to: &Plane,
    regions: &[Region2],
) -> Result<(f64, f64)> {
    let regions: Vec<_> = regions.iter().map(convert::region2).collect();
    extrude::plane_gap(
        &convert::plane(sketch),
        &convert::plane(from),
        &convert::plane(to),
        &regions,
    )
    .map_err(crate::error::status)
}

/// `plane` moved by `by` along `sketch`'s normal, its axes kept ([`extrude::plane_raised`]): an
/// extrude's end on a slanted face moved along the extrusion.
///
/// # Errors
///
/// [`Error::Refused`] for a distance or an origin that is not finite.
pub fn plane_raised(sketch: &Plane, plane: &Plane, by: f64) -> Result<Plane> {
    extrude::plane_raised(&convert::plane(sketch), &convert::plane(plane), by)
        .map(|f| convert::record_plane(&f))
        .map_err(crate::error::status)
}

/// Which side of `from` and of `to` holds what lies past `from` and short of `to` along
/// `travel`, each `true` for the side the plane's normal points to
/// ([`extrude::slab_sides`]): the two cuts that keep an extrude's tools between its ends.
///
/// # Errors
///
/// [`Error::Refused`] for a plane along `travel`, or a `travel` that is zero or not finite.
pub fn slab_sides(travel: Vec3, from: &Plane, to: &Plane) -> Result<(bool, bool)> {
    extrude::slab_sides(
        convert::vec3(travel),
        &convert::plane(from),
        &convert::plane(to),
    )
    .map_err(crate::error::status)
}

/// A channel filled by [`fill_channel`] ([`fill::Filled`] in the record's types).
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

/// Why [`fill_channel`] refuses a fill, and the size that builds where there is one (the
/// kernel's [`FillFailure`] and its fit).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillRefusal {
    /// Why.
    pub why: FillFailure,
    /// The nearest size that builds (a face's height or depth), where there is one.
    pub fit: Option<f64>,
}

/// [`fill_channel`]'s answer inside [`run`]: a fill or its refusal, neither an error.
struct Filling(std::result::Result<ChannelFill, FillRefusal>);

impl Answer for Filling {}

/// The channel between the walls `left` and `right` filled with `options`
/// ([`fill::fill`]): the depth measured along `depth_normal` from the deeper toe where it is
/// given, else from the chord. A refusal the kernel types ([`FillFailure`]) comes back as
/// `Ok(Err(..))` with its fit.
///
/// # Errors
/// [`Error::Refused`] for walls, a normal, contours or a depth the kernel refuses as input;
/// the kernel's other errors.
pub fn fill_channel(
    left: &[Seg2],
    right: &[Seg2],
    depth_normal: Option<Vec2>,
    options: &FillOptions,
) -> Result<std::result::Result<ChannelFill, FillRefusal>> {
    let channel = fill::Channel {
        left: left.iter().map(convert::seg2).collect(),
        right: right.iter().map(convert::seg2).collect(),
        depth_normal: depth_normal.map(convert::vec2),
    };
    let out = run("fill_channel", |k| match fill::fill(k, &channel, options) {
        Ok(f) => Ok(Filling(Ok(ChannelFill {
            region: convert::record_region2(&f.region),
            channel_depth: f.channel_depth,
            filled_depth: f.filled_depth,
            through: f.through,
            notes: f.notes,
        }))),
        Err(e) => match e.failure().map(|f| &f.reason) {
            Some(&Reason::Fill(why)) => Ok(Filling(Err(FillRefusal {
                why,
                fit: e.fit().map(|f| f.size),
            }))),
            _ => Err(e),
        },
    })?;
    Ok(out.0)
}

/// [`fill_margin`]'s answer inside [`run`].
struct Margin(f64);

impl Answer for Margin {}

/// The depth margin the fill of the channel between the walls `left` and `right` keeps from what
/// a face touches ([`fill::margin`], in the record's types): computed by the kernel only, for a
/// caller that compares walls against it.
///
/// # Errors
/// The kernel's errors (a session it cannot run).
pub fn fill_margin(left: &[Seg2], right: &[Seg2]) -> Result<f64> {
    let channel = fill::Channel {
        left: left.iter().map(convert::seg2).collect(),
        right: right.iter().map(convert::seg2).collect(),
        depth_normal: None,
    };
    Ok(run("fill_margin", |k| Ok(Margin(fill::margin(k, &channel))))?.0)
}

/// Two walls cut back to the line touching both from one side ([`bridge_walls`], the kernel's
/// [`bridge::Bridge`] in the record's types).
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

/// [`bridge_walls`]'s answer inside [`run`]: the walls or the refusal, neither an error.
struct Bridging(std::result::Result<BridgedWalls, FillRefusal>);

impl Answer for Bridging {}

/// `left` and `right` (each one line or one arc) cut back to the line touching both from `up`'s
/// side, the face `below` that line ([`bridge::bridge`]): each wall from its toe down to where
/// the walls meet or come nearest, ready for [`fill_channel`]. A refusal the kernel types
/// ([`FillFailure::NoTouchingLine`], [`FillFailure::FaceBelowRoot`]) comes back as `Ok(Err(..))`
/// with its fit.
///
/// # Errors
/// [`Error::Refused`] for walls, a side or a depth the kernel refuses as input; the kernel's
/// other errors.
pub fn bridge_walls(
    left: &Seg2,
    right: &Seg2,
    up: Vec2,
    below: f64,
) -> Result<std::result::Result<BridgedWalls, FillRefusal>> {
    let (l, r, u) = (convert::seg2(left), convert::seg2(right), convert::vec2(up));
    let out = run("bridge_walls", |k| {
        match bridge::bridge(k, &l, &r, u, below) {
            Ok(b) => Ok(Bridging(Ok(BridgedWalls {
                left: b.left.iter().map(convert::record_seg2).collect(),
                right: b.right.iter().map(convert::record_seg2).collect(),
                toes: b.toes.map(convert::record_vec2),
                normal: convert::record_vec2(b.normal),
                depth: b.depth,
            }))),
            Err(e) => match e.failure().map(|f| &f.reason) {
                Some(&Reason::Fill(why)) => Ok(Bridging(Err(FillRefusal {
                    why,
                    fit: e.fit().map(|f| f.size),
                }))),
                _ => Err(e),
            },
        }
    })?;
    Ok(out.0)
}

/// A planar face of a body lying in a plane, as [`planar_faces_on`] reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarFaceOn {
    /// The face's index in the body's record.
    pub face: usize,
    /// The face's outward unit normal.
    pub outward: Vec3,
    /// The face as regions in the plane's coordinates, holes included.
    pub regions: Vec<Region2>,
}

impl Answer for Vec<PlanarFaceOn> {}
impl Answer for Vec<SectionRegion> {}
impl Answer for Vec<Region2> {}
impl Answer for PlanarFaceOutline {}

/// One analytic segment of a planar face's outline in 3D model coordinates, as
/// [`planar_face_outline`] reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutlineSegment {
    /// Straight segment from `a` to `b`.
    Line {
        /// Start point (mm).
        a: Vec3,
        /// End point (mm).
        b: Vec3,
    },
    /// Circular arc sweeping `sweep_rad` (right-handed about `axis`) from `start`.
    Arc {
        /// Circle centre (mm).
        center: Vec3,
        /// Circle radius (mm).
        radius: f64,
        /// Unit plane normal (axis of rotation).
        axis: Vec3,
        /// Start point on the circle (mm).
        start: Vec3,
        /// Signed sweep angle in radians, right-handed about `axis`.
        sweep_rad: f64,
    },
    /// Full circle sweeping `sweep_rad` (±2π, right-handed about `axis`) from `start`.
    Circle {
        /// Circle centre (mm).
        center: Vec3,
        /// Circle radius (mm).
        radius: f64,
        /// Unit plane normal (axis of rotation).
        axis: Vec3,
        /// Start point on the circle (mm).
        start: Vec3,
        /// Signed full-turn sweep angle in radians (±2π), right-handed about `axis`.
        sweep_rad: f64,
    },
}

/// One connected region of a planar face's outline, as [`planar_face_outline`] reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineRegion {
    /// Outer loop, counter-clockwise about the face's outward unit normal.
    pub outer: Vec<OutlineSegment>,
    /// Inner hole loops, clockwise about the face's outward unit normal.
    pub holes: Vec<Vec<OutlineSegment>>,
}

/// One analytic planar face's exact outline in 3D model coordinates, as
/// [`planar_face_outline`] reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarFaceOutline {
    /// A point on the face's plane (mm).
    pub origin: Vec3,
    /// The face's outward unit normal.
    pub normal: Vec3,
    /// The face's regions in canonical order.
    pub regions: Vec<OutlineRegion>,
}

fn map_outline_segment(s: sheet::OutlineSegment) -> OutlineSegment {
    match s {
        sheet::OutlineSegment::Line { a, b } => OutlineSegment::Line {
            a: Vec3::from(a),
            b: Vec3::from(b),
        },
        sheet::OutlineSegment::Arc {
            center,
            radius,
            axis,
            start,
            sweep_rad,
        } => OutlineSegment::Arc {
            center: Vec3::from(center),
            radius,
            axis: Vec3::from(axis),
            start: Vec3::from(start),
            sweep_rad,
        },
        sheet::OutlineSegment::Circle {
            center,
            radius,
            axis,
            start,
            sweep_rad,
        } => OutlineSegment::Circle {
            center: Vec3::from(center),
            radius,
            axis: Vec3::from(axis),
            start: Vec3::from(start),
            sweep_rad,
        },
    }
}

/// One analytic planar face of `body` (at `face` in `order`), read as exact 3D outline regions
/// (lines, arcs and full circles in model millimetres, [`sheet::planar_face_outline`]). Nothing
/// is changed.
///
/// # Errors
/// [`Error::Argument`] when `face` is out of range; [`Error::Empty`] for a body without edges;
/// the kernel's refusal for a non-analytic face, a face over the edge limit, or a free-form
/// boundary edge; those of the session.
pub fn planar_face_outline(body: &Body, order: &Order, face: usize) -> Result<PlanarFaceOutline> {
    let Some(&face_id) = order.faces.get(face) else {
        return Err(Error::Argument);
    };
    let read = read_body("planar_face_outline", body, |k, b| {
        let Some(tolerance) = read::planar_edges_tolerance(b) else {
            return Ok(None);
        };
        let outline = sheet::planar_face_outline(k, b, face_id, tolerance)?;
        Ok(Some(PlanarFaceOutline {
            origin: Vec3::from(outline.origin),
            normal: Vec3::from(outline.normal),
            regions: outline
                .regions
                .into_iter()
                .map(|r| OutlineRegion {
                    outer: r.outer.into_iter().map(map_outline_segment).collect(),
                    holes: r
                        .holes
                        .into_iter()
                        .map(|h| h.into_iter().map(map_outline_segment).collect())
                        .collect(),
                })
                .collect(),
        }))
    })?;
    read.ok_or(Error::Empty)
}

/// Every planar face of `body` lying in `plane` (its boundary within `tolerance` of it), with its
/// outward unit normal and its regions in the plane's coordinates ([`sheet::planar_face_regions`]),
/// in the record's face order. Nothing is changed.
///
/// # Errors
/// [`Error::Argument`] for a `tolerance` that is not positive and finite; the kernel's refusal for
/// a face on the plane whose outward side is not decided or whose edges are not read exactly in
/// the plane; those of the session.
pub fn planar_faces_on(
    body: &Body,
    order: &Order,
    plane: &Plane,
    tolerance: f64,
) -> Result<Vec<PlanarFaceOn>> {
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(Error::Argument);
    }
    let frame = convert::plane(plane);
    read_body("planar_faces_on", body, |k, b| {
        let found = std::cell::RefCell::new(Vec::new());
        sheet::planar_face_regions(k, b, &frame, tolerance, |face, normal| {
            let Some(normal) = normal else {
                return Ok(false);
            };
            if !sheet::boundary_in_plane(k, b, face, &frame, tolerance)? {
                return Ok(false);
            }
            let natural =
                measure::outward_is_natural(b, face).ok_or(solidcore::SolidError::Unsupported {
                    operation: "planar_faces_on",
                    reason: "a face whose outward side is not decided",
                })?;
            found
                .borrow_mut()
                .push((face, if natural { normal } else { -normal }));
            Ok(false)
        })?;
        let mut out = Vec::new();
        for (face, outward) in found.into_inner() {
            let Some(index) = order.faces.iter().position(|f| *f == face) else {
                return Err(solidcore::SolidError::Unsupported {
                    operation: "planar_faces_on",
                    reason: "a face outside the body's record",
                });
            };
            let read = sheet::planar_face_regions(k, b, &frame, tolerance, |f, _| Ok(f == face))?;
            out.push(PlanarFaceOn {
                face: index,
                outward: convert::record_vec3(outward),
                regions: read.regions.iter().map(convert::record_region2).collect(),
            });
        }
        out.sort_by_key(|f| f.face);
        Ok(out)
    })
}

/// One planar face of a body parallel to a plane, as [`parallel_faces`] reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct ParallelFace {
    /// The face as regions in the plane's coordinates, holes included.
    pub regions: Vec<Region2>,
    /// The face's level along the plane's normal (0 in the plane).
    pub level: f64,
    /// Whether the face's outward normal is the plane's normal.
    pub up: bool,
}

/// A body's faces seen along a plane's normal, as [`parallel_faces`] reads them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParallelFaces {
    /// The planar faces parallel to the plane, in the body's face order.
    pub faces: Vec<ParallelFace>,
    /// Faces along the normal (walls).
    pub walls: usize,
    /// Faces neither parallel to the plane nor along its normal: counted, not read.
    pub other: usize,
    /// The tolerance the faces were read to (mm), the body's own
    /// ([`read::planar_edges_tolerance`]).
    pub tolerance: f64,
}

/// `body`'s faces seen along `plane`'s normal ([`sheet::parallel_faces`]): every planar face
/// parallel to the plane read exactly as regions in the plane's coordinates, with its level and
/// whether it faces along the normal, and the counts of the walls along the normal and of the
/// other faces, read to the body's own tolerance ([`read::planar_edges_tolerance`]). Nothing is
/// changed.
///
/// # Errors
/// [`Error::Empty`] for a body without edges; the kernel's refusal for a parallel face whose
/// edges are not read exactly in the plane or whose outward side is not decided; those of the
/// session.
pub fn parallel_faces(body: &Body, plane: &Plane) -> Result<ParallelFaces> {
    let frame = convert::plane(plane);
    let read = read_body("parallel_faces", body, |k, b| {
        let Some(tolerance) = read::planar_edges_tolerance(b) else {
            return Ok(None);
        };
        let read = sheet::parallel_faces(k, b, &frame, tolerance)?;
        Ok(Some(ParallelFaces {
            faces: read
                .faces
                .iter()
                .map(|f| ParallelFace {
                    regions: f.regions.iter().map(convert::record_region2).collect(),
                    level: f.level,
                    up: f.up,
                })
                .collect(),
            walls: read.walls,
            other: read.other,
            tolerance,
        }))
    })?;
    read.ok_or(Error::Empty)
}

/// `body`'s section by `plane` as closed regions in the plane's coordinates, loops joined end to
/// end within `tolerance` and holes placed ([`section::plane_section_regions`]). Nothing is
/// changed.
///
/// # Errors
/// [`Error::Argument`] for a `tolerance` that is not positive and finite; the kernel's refusal for
/// a section that is not read exactly, does not close or whose loops' places are not decided;
/// those of the session.
pub fn plane_section_regions(body: &Body, plane: &Plane, tolerance: f64) -> Result<Vec<Region2>> {
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(Error::Argument);
    }
    let frame = convert::plane(plane);
    read_body("plane_section_regions", body, |k, b| {
        let regions = section::plane_section_regions(k, b, &frame, tolerance)?;
        Ok(regions
            .iter()
            .map(convert::record_region2)
            .collect::<Vec<_>>())
    })
}

/// [`plane_section_regions`], kept to what every one of `half_spaces` keeps. Each is a point of its
/// own plane and that plane's normal, which points away from what is kept. A strip no deeper than
/// `tolerance` is neither cut off nor kept, so a half-space whose plane is `plane` keeps the whole
/// section. The boundary of a region stays the section's own, cut where a half-space ends it.
///
/// # Errors
/// Those of [`plane_section_regions`] and of [`planar_regions_boolean`]; [`Error::Argument`] also
/// for a half-space whose point is not finite or whose normal has no direction.
pub fn plane_section_regions_within(
    body: &Body,
    plane: &Plane,
    half_spaces: &[(Vec3, Vec3)],
    tolerance: f64,
) -> Result<Vec<Region2>> {
    let regions = plane_section_regions(body, plane, tolerance)?;
    let reach = regions
        .iter()
        .fold(Aabb2::EMPTY, |all, r| all.union(&r.bounds()));
    match kept_in_plane(plane, &reach, half_spaces, tolerance).ok_or(Error::Argument)? {
        Kept::All => Ok(regions),
        Kept::Nothing => Ok(Vec::new()),
        Kept::Within(outer) => {
            let kept = Region2 {
                outer,
                holes: Vec::new(),
            };
            planar_regions_boolean(&regions, &[kept], BooleanOp::Intersect, tolerance)
        }
    }
}

/// One region of a body's section, measured ([`section_measure`]): each value with the bound the
/// kernel proves on its measuring of the region as [`plane_section_regions`] reads it. A section
/// curve within the tolerance of a line is read as that line, and what that moves is in no bound.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionRegion {
    /// The region itself, in the plane's coordinates.
    pub region: Region2,
    /// Its area, its holes taken away.
    pub area: f64,
    /// The bound on [`SectionRegion::area`].
    pub area_bound: f64,
    /// The length of its loops, the outer one and every hole's.
    pub perimeter: f64,
    /// The bound on [`SectionRegion::perimeter`].
    pub perimeter_bound: f64,
    /// Its centroid, in the world.
    pub centroid: Vec3,
    /// How far from [`SectionRegion::centroid`] the exact centroid may lie in the plane, before the
    /// rounding of placing it in the world, which grows with the plane's distance from the origin.
    pub centroid_bound: f64,
    /// How many holes it has.
    pub holes: usize,
}

/// `body`'s section by `plane`, each region's area, perimeter and centroid measured on its exact
/// boundary ([`section_measure::section_measure`]), in [`plane_section_regions`]'s order; none
/// where the plane does not cut the body. Nothing is changed.
///
/// # Errors
/// Those of [`plane_section_regions`]; the kernel's refusal for a region it does not measure.
pub fn section_measure(body: &Body, plane: &Plane, tolerance: f64) -> Result<Vec<SectionRegion>> {
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(Error::Argument);
    }
    let frame = convert::plane(plane);
    read_body("section_measure", body, |k, b| {
        let regions = section_measure::section_measure(k, b, &frame, tolerance)?;
        Ok(regions
            .iter()
            .map(|r| SectionRegion {
                area: r.measure.area.value,
                area_bound: r.measure.area.bound,
                perimeter: r.measure.perimeter.value,
                perimeter_bound: r.measure.perimeter.bound,
                centroid: convert::record_vec3(r.centroid),
                centroid_bound: r.measure.centroid_bound,
                holes: r.holes,
                region: convert::record_region2(&r.region),
            })
            .collect::<Vec<_>>())
    })
}

/// Whether `a` and `b` share area, by `eps` ([`kp::regions_overlap`]); `None` where that is not
/// decided.
#[must_use]
pub fn regions_overlap(a: &Region2, b: &Region2, eps: f64) -> Option<bool> {
    kp::regions_overlap(&convert::region2(a), &convert::region2(b), eps)
}

/// For each box of `boxes`, the group it falls in: boxes that meet, directly or through others,
/// share one group (a union-find over a sweep along x). Coincident boxes join the first of them
/// before the sweep, so repeated pads cost one visit each rather than one per pair.
fn groups_of_meeting(boxes: &[cad_geom::Aabb3]) -> Vec<usize> {
    let key = |i: usize| {
        boxes
            .get(i)
            .map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z])
    };
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| {
        key(a)
            .into_iter()
            .flatten()
            .zip(key(b).into_iter().flatten())
            .map(|(a, b)| a.total_cmp(&b))
            .find(|o| !o.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut parent: Vec<usize> = (0..boxes.len()).collect();
    let mut unique = Vec::new();
    let mut previous: Option<usize> = None;
    for i in order {
        if let Some(p) = previous.filter(|p| key(*p) == key(i)) {
            if let Some(slot) = parent.get_mut(i) {
                *slot = p;
            }
        } else {
            unique.push(i);
            previous = Some(i);
        }
    }
    for (k, &i) in unique.iter().enumerate() {
        let Some(a) = boxes.get(i) else { continue };
        for &j in unique.iter().skip(k + 1) {
            let Some(b) = boxes.get(j) else { continue };
            if b.min.x > a.max.x {
                break;
            }
            if a.meets(b) {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                if let Some(slot) = parent.get_mut(ri) {
                    *slot = rj;
                }
            }
        }
    }
    (0..boxes.len()).map(|i| root(&mut parent, i)).collect()
}

#[cfg(test)]
mod grouping_tests {
    use super::*;

    fn square(x: f64, size: f64) -> cad_geom::Aabb3 {
        cad_geom::Aabb3 {
            min: Vec3::new(x, 0.0, 0.0),
            max: Vec3::new(x + size, size, 0.0),
        }
    }

    #[test]
    fn coincident_boxes_use_one_sweep_representative() {
        let mut boxes = vec![square(0.0, 1.0); 50_000];
        boxes.push(square(0.5, 1.0));
        boxes.push(square(10.0, 1.0));
        let groups = groups_of_meeting(&boxes);
        assert!(groups.iter().take(50_001).all(|g| *g == groups[0]));
        assert_ne!(groups[50_001], groups[0]);
    }
}
