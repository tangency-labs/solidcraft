//! High-level surface and skin creation (`SM_API`): extrusions, sweeps, ruled and
//! skinned B-spline surfaces, surfaces of revolution, and lofted (skinned) solids
//! from profile curves or face loops.
//!
//! Upstream: `source/SM_API/src/SmApiSurfaces.cpp`, `source/SM_API/src/SmApiPrimitives.cpp`,
//! `source/SM_API/inc/SmApiSurfaces.h`, `source/SM_API/inc/SmApiPrimitives.h`.
//!
//! | Rust                                         | Upstream                                       |
//! |----------------------------------------------|------------------------------------------------|
//! | `validate_skin_primitive_inputs` (private)   | `SmApiValidateSkinPrimitiveInputs` (static)    |
//! | `copy_skin_primitive_curves` (private)       | `SmApiCopySkinPrimitiveCurves` (static)        |
//! | [`create_skin_primitive`], [`SkinPrimitive`] | `SmApiCreateSkinPrimitive`                     |
//! | [`create_skin_primitive_with_sources`], [`SkinSources`], [`NotTraced`] | (not upstream: #3139) |
//! | [`create_skin_primitive_with_ends`] | (not upstream: the skin with [`SkinEnd`]s) |
//! | [`create_skin_primitive_with_sources_and_ends`] | (not upstream: both) |
//! | [`create_skin_from_faces`], [`SkinFromFaces`] | `SmApiCreateSkinFromFaces`                    |
//! | [`create_extrude`]                           | `SmApiCreateExtrude`                           |
//! | [`create_sweep`]                             | `SmApiCreateSweep`                             |
//! | [`create_ruled_surface`]                     | `SmApiCreateRuledSurface`                      |
//! | [`create_surface_revolution`]                | `SmApiCreateSurfaceRevolution`                 |
//! | [`create_skin`]                              | `SmApiCreateSkin`                              |
//!
//! Deviations:
//! - **Out-params.** The created surface, B-rep or faces are the return value; on
//!   failure there is none (upstream clears `rpResult` and the optional face arrays).
//! - **Result types.** The extrude, sweep, ruled and skin entry points return the
//!   [`BSplineSurface`] upstream creates (declared `SmSurface*&`); the surface of
//!   revolution is the first [`Surface`] of the swept B-rep, as upstream.
//! - **Context.** `SmApiGetOrCreateContext()` is the caller's [`Kernel`], passed only
//!   where a callee takes it (curve copies).
//! - **Pointers.** A `NULL` curve that upstream tests for is `None`
//!   ([`create_surface_revolution`], the profile curves of [`create_skin_primitive`]);
//!   the other entry points dereference their curves unchecked upstream and take
//!   references.
//! - **Statuses.** `SM_ERR_INVALID_INPUT` is [`SolidError::InvalidInput`]; `SM_ERR` is
//!   [`SolidError::Upstream`] with [`crate::error::SM_ERR`]. Errors of the called
//!   constructors pass through unchanged.
//! - **Skin sources** (not upstream, tangency-labs/solidcore#3139).
//!   [`create_skin_primitive_with_sources`] builds the skin [`create_skin_primitive`]
//!   builds and also says which profile curves each side face was swept from, traced
//!   through the construction ([`SkinSources`]).
//! - [`create_extrude`] makes a 2D curve's NURB 3D in place, as upstream (the curve
//!   is the caller's, taken `&mut`).
//! - The B-rep entry points ([`create_skin_primitive`], [`create_skin_from_faces`],
//!   [`create_surface_revolution`]) validate and copy their inputs as upstream and run
//!   the `SmPrimitiveCreation` method on a new B-rep through a [`PrimitiveModel`];
//!   the faces of [`create_skin_from_faces`] are `(&Brep, id)` pairs.
//! - [`create_surface_revolution`] copies the curve with the infallible
//!   [`BSplineCurve::copy`]; upstream `SmCurve::Copy` can fail (only on allocation
//!   failure) and then returns `SM_ERR`, a path the port does not have.

use crate::curve::curve::Curve;
use crate::error::sweep::SweepFailure;
use crate::error::{EntityRef, Failure, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::SkinnedSurfaceOptions;
use crate::nurbs::knots::MAX_DEGREE;
use crate::nurbs::math::CPoint;
use crate::nurbs::nurbs_srf::split_srf;
use crate::nurbs::srf_basic::Direction;
use crate::primitive::primitive_creation::model::PrimitiveModel;
use crate::primitive::primitive_creation::p3::skin_sources::SkinTrace;
pub use crate::primitive::primitive_creation::p3::skin_sources::{NotTraced, SkinSources};
use crate::primitive::primitive_creation::p3::RepeatedSweepOptions;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::sweep::skin_ends::{SkinEnd, SkinStarts};
use crate::sweep::skin_flat_walls::wall_flatness;
use crate::sweep::skin_through_stack::WALLS_CROSS;
use crate::topology::{Brep, FaceId};

const OP_SKIN_PRIMITIVE: &str = "sweep::api_surfaces::create_skin_primitive";
const OP_REVOLUTION: &str = "sweep::api_surfaces::create_surface_revolution";
const OP_SKIN: &str = "sweep::api_surfaces::create_skin";
const OP_SKIN_FROM_FACES: &str = "sweep::api_surfaces::create_skin_from_faces";

/// The sweep approximation tolerance `SmApiCreateSweep` passes to
/// `CreateSweepSurface` (`dTol`).
pub const SWEEP_APPROX_TOL: f64 = 1.0e-5;

/// A lofted solid and its faces ([`create_skin_primitive`]'s outputs).
#[derive(Debug, Default)]
pub struct SkinPrimitive {
    /// `rpResult`: the lofted solid.
    pub brep: Brep,
    /// `pOptStartFaces`: the start cap faces.
    pub start_faces: Vec<FaceId>,
    /// `pOptSideFaces`: the side loft faces.
    pub side_faces: Vec<FaceId>,
    /// `pOptEndFaces`: the end cap faces.
    pub end_faces: Vec<FaceId>,
}

/// A solid lofted between face loops ([`create_skin_from_faces`]'s outputs).
#[derive(Debug, Default)]
pub struct SkinFromFaces {
    /// `rpResult`: the B-rep holding the lofted faces.
    pub brep: Brep,
    /// `rNewFaces`: the lofted faces.
    pub new_faces: Vec<FaceId>,
}

/// Validates the public skin-profile structure before any input curve is copied
/// (`SmApiValidateSkinPrimitiveInputs`): at least two profiles, a degree of 1 to 3,
/// every profile non-empty, the profile counts adding up to the curve count and no
/// `NULL` curve.
fn validate_skin_primitive_inputs(
    curves_in_each_profile: &[usize],
    curves_3d: &[Option<&Curve>],
    degree: usize,
) -> Result<()> {
    if curves_in_each_profile.len() < 2 || !(1..=3).contains(&degree) {
        return Err(SolidError::invalid_input(
            OP_SKIN_PRIMITIVE,
            "fewer than two profiles or degree outside 1..=3",
        ));
    }

    let mut curve_count: usize = 0;
    for &profile_curve_count in curves_in_each_profile {
        // curve_count never exceeds the curve count (checked below on every step)
        let remaining = curves_3d.len().saturating_sub(curve_count);
        if profile_curve_count == 0 || profile_curve_count > remaining {
            return Err(SolidError::invalid_input(
                OP_SKIN_PRIMITIVE,
                "empty profile or more profile curves than curves",
            ));
        }
        curve_count += profile_curve_count;
    }

    if curve_count != curves_3d.len() {
        return Err(SolidError::invalid_input(
            OP_SKIN_PRIMITIVE,
            "profile curve counts do not add up to the curve count",
        ));
    }

    if curves_3d.iter().any(Option::is_none) {
        return Err(SolidError::invalid_input(
            OP_SKIN_PRIMITIVE,
            "NULL profile curve",
        ));
    }

    Ok(())
}

/// Deep-copies the caller's skin profiles for the consuming
/// `SmPrimitiveCreation::CreateSkinPrimitive` (`SmApiCopySkinPrimitiveCurves`).
///
/// # Errors
///
/// The first failing `Copy`; `SM_ERR_NULL_POINTER` for a `NULL` curve (rejected by
/// the validation before upstream gets here).
fn copy_skin_primitive_curves(k: &Kernel, input_curves: &[Option<&Curve>]) -> Result<Vec<Curve>> {
    let mut curve_copies = Vec::new();
    for curve in input_curves {
        let curve = curve
            .ok_or_else(|| SolidError::sweep(OP_SKIN_PRIMITIVE, SweepFailure::NullProfileCurve))?;
        curve_copies.push(curve.copy(k)?);
    }
    Ok(curve_copies)
}

/// A lofted solid (skin) through profiles of `curves_3d`, `curves_in_each_profile`
/// curves each, of degree `degree` in the loft direction (1 linear, 2 quadratic,
/// 3 cubic), capped at both ends with `cap_ends` (`SmApiCreateSkinPrimitive`). The
/// caller's curves are copied, never changed.
///
/// # Errors
///
/// `InvalidInput` for fewer than two profiles, a degree outside `1..=3`, an empty
/// profile, profile counts that do not add up to the curve count or a `None` curve;
/// the error of a failing curve copy; [`SolidError::Unported`] otherwise
/// (`SmBrep::SmBrep`, until the B-rep constructor is ported).
pub fn create_skin_primitive(
    k: &mut Kernel,
    curves_in_each_profile: &[usize],
    curves_3d: &[Option<&Curve>],
    degree: usize,
    cap_ends: bool,
) -> Result<SkinPrimitive> {
    skin_primitive(
        k,
        curves_in_each_profile,
        curves_3d,
        degree,
        cap_ends,
        [SkinEnd::Free; 2],
        SkinStarts::default(),
        None,
    )
}

/// [`create_skin_primitive`] with how the skin leaves its first profile and arrives at its
/// last (not upstream). A [`SkinEnd::Square`] end leaves square to its profile's plane, on the
/// side the next profile is on, each point with the end's weight times the speed of its
/// straight way to the next profile ([`crate::sweep::skin_ends`]); with both ends
/// [`SkinEnd::Free`] the skin is `create_skin_primitive`'s, bit for bit.
///
/// # Errors
///
/// Those of [`create_skin_primitive`]; for a square end, `InvalidInput` for an end profile or
/// its neighbour that does not span a unique plane (non-planar curves or straight lines), a
/// weight that is not a number above 0, and an end whose neighbouring profile's centre lies in
/// its plane (no side to leave to).
///
/// `starts` says where each closed profile starts ([`SkinStarts`]), and `starts.matched` which
/// profiles come matched and started alike
/// ([`crate::sweep::loft_sections::match_loft_section_runs`]). With `SectionMatch::All` every
/// closed profile keeps its start and winding as given, full circles included, whatever
/// `align_circle_seams` says. With `SectionMatch::Turns` one keeps them where its plane turns
/// from the one before without facing back, unless either of the two is a full circle.
/// Everything else, and every profile with `SectionMatch::Unmatched`, has its start aligned with
/// the profile planes superposed by their least rotation, as closed-section matching does; there
/// a full circle keeps its drawn start when `align_circle_seams` is false.
/// With [`SkinStarts::default`] and both ends free the skin is `create_skin_primitive`'s.
pub fn create_skin_primitive_with_ends(
    k: &mut Kernel,
    curves_in_each_profile: &[usize],
    curves_3d: &[Option<&Curve>],
    degree: usize,
    cap_ends: bool,
    ends: [SkinEnd; 2],
    starts: SkinStarts,
) -> Result<SkinPrimitive> {
    skin_primitive(
        k,
        curves_in_each_profile,
        curves_3d,
        degree,
        cap_ends,
        ends,
        starts,
        None,
    )
}

/// Build a Loft skin and refuse one whose walls pass through each other where a straight wall
/// between them reverses, or whose whole outline shrinks to a point between two sections and
/// opens again turned about it. General skin constructors retain their geometry and acceptance
/// rules.
///
/// # Errors
/// Those of [`create_skin_primitive_with_ends`], `InvalidInput` when walls cross or meet in one
/// point, or those of [`refuse_folded_wall`].
pub fn create_loft_primitive(
    k: &mut Kernel,
    curves_in_each_profile: &[usize],
    curves_3d: &[Option<&Curve>],
    degree: usize,
    cap_ends: bool,
    ends: [SkinEnd; 2],
    starts: SkinStarts,
) -> Result<SkinPrimitive> {
    let mut skin = spline_skin_primitive(
        k,
        curves_in_each_profile,
        curves_3d,
        degree,
        cap_ends,
        ends,
        starts,
        None,
    )?;
    // Every wall as the spline it was made, so that a flat one still has its profile rows.
    let mut nets = Vec::new();
    for &face in &skin.side_faces {
        if let Some(surface) = crate::topology::face::p2::surface(&skin.brep, face)? {
            if let SurfaceKind::BSpline(net) = surface.kind() {
                nets.push(net.copy());
            }
        }
    }
    crate::sweep::skin_flat_walls::flat_walls_as_planes(k, &mut skin.brep, &skin.side_faces)?;
    let near = skin.brep.tolerance();
    // Flat walls too: a wall lying in one plane still reverses where its ends pass each other.
    for net in &nets {
        refuse_crossing_walls(k, net, &nets, near)?;
    }
    // (a wall that is no spline says nothing about its outline)
    if nets.len() == skin.side_faces.len() {
        refuse_outline_through_a_point(k, &nets, near)?;
    }
    refuse_folded_wall(k, &skin, curves_3d)?;
    Ok(skin)
}

/// Refuse a Loft's skin with a side wall proved to fold or cross itself (#33629). A wall that
/// stands alone is asked in full. One with others beside it is refused only where it is flat and
/// the two profiles it lies between cross each other on it (solidcraft#41818): every ruling
/// through that point has no length, so the wall is two pieces that touch there, one of them the
/// other way up. Its other folds are left to [`refuse_crossing_walls`]: a step whose corner moves
/// past the wall below it turns its edge round, so that wall folds, though the outline never
/// crosses itself. A loft whose own section curve was drawn crossing itself (e.g. a looped spline)
/// is also left alone so released behaviour on self-crossing curves stays intact. As with the
/// crossing walls, this is the Loft's to ask: the general skin constructors keep what they accept.
///
/// # Errors
/// [`SweepFailure::LoftWallsFold`] for such a wall; a cancellation.
pub fn refuse_folded_wall(
    k: &Kernel,
    skin: &SkinPrimitive,
    curves_3d: &[Option<&Curve>],
) -> Result<()> {
    use crate::sweep::skin_flat_walls::{
        any_section_crosses_itself, check_skin_face_unfolded, refuse_crossed_sections,
    };
    let near = skin.brep.tolerance();
    if let &[face] = skin.side_faces.as_slice() {
        if any_section_crosses_itself(k, curves_3d, near)? {
            return Ok(());
        }
        return check_skin_face_unfolded(k, &skin.brep, face);
    }
    for &face in &skin.side_faces {
        refuse_crossed_sections(k, &skin.brep, face, curves_3d)?;
    }
    Ok(())
}

/// The stations between the first and the last section at which a straight wall is measured.
const WALL_STATIONS: i32 = 32;

/// How far (mm) a corner typed to a hundredth of a millimetre may lie from where it was meant: half
/// a hundredth in each of its two coordinates in the section's plane.
const TYPED_CORNER: f64 = 0.005 * std::f64::consts::SQRT_2;

/// How far (mm) corners typed to a hundredth of a millimetre may put a row of a straight wall's
/// controls off the wall's direction. A section's edge has two such corners, so its ends lie up to
/// two of [`TYPED_CORNER`] apart across its line. The smooth curve through sections evenly apart
/// carries up to three times a section's error to a control between them (through three sections
/// `A`, `M` and `C` that control is `2M - (A + C) / 2`), and the direction, read off the longest
/// row, is itself out by up to two over that row's length: `(3 + 1) * 2` in all. The angle this
/// allows a wall follows from its length: a long one may hardly turn, a short one more.
const TYPED_WALL: f64 = 8.0 * TYPED_CORNER;

/// How thick (mm) the piece two crossing walls turn inside out must be for the loft to be refused
/// ([`turned_piece`], [`gap_beside`]). A thinner one cannot be seen, and the body still closes.
const TURNED_PIECE: f64 = 0.01;

/// The part of `p` square to the unit direction `d`.
fn square_to(p: Vec3, d: Vec3) -> Vec3 {
    p - d * p.dot(d)
}

/// The unit direction that every row of `rows` runs along as a straight line, taken from the
/// longest reach of any row, and the bound the rows are straight to: `exact` where each lies within
/// it, else how far the worst stands off, up to [`TYPED_WALL`]. `None` when a row leaves the
/// direction by more (a curved or a twisted wall) or no row is longer than that bound.
fn straight_along(rows: &[Vec<Vec3>], exact: f64) -> Option<(Vec3, f64)> {
    let (length, d) = rows
        .iter()
        .filter_map(|row| Some((*row.first()?, row)))
        .flat_map(|(first, row)| {
            row.iter()
                .filter_map(move |p| (*p - first).length_and_unit())
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    let limit = exact.max(TYPED_WALL);
    let mut bound = exact;
    for row in rows {
        let first = *row.first()?;
        for p in row {
            let off = square_to(*p - first, d).length();
            if off.is_nan() || off > limit {
                return None;
            }
            bound = bound.max(off);
        }
    }
    (length > bound).then_some((d, bound))
}

/// The ranges between the knots of `s` along the profile.
fn profile_spans(s: &BSplineSurface) -> Result<Vec<(f64, f64)>> {
    let (knots, _) = s.knots(SurfParamType::V, None)?;
    Ok(knots
        .windows(2)
        .filter_map(|pair| Some((*pair.first()?, *pair.get(1)?)))
        .filter(|(v0, v1)| v0 < v1)
        .collect())
}

#[cfg(test)]
thread_local! {
    /// How many profile curves [`station_row`] has cut out of a surface on this thread.
    static STATION_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether every one of a wall's control `rows` runs from its first end to its last forwards along
/// `d`. Then so does the wall at every station, and it never turns round: the wall's weights are
/// positive and constant along each row ([`refuse_crossing_walls`] asks for both), so the way
/// between its ends at a station is a mean of the rows' ways, with weights that are not negative.
fn keeps_its_way(rows: &[Vec<Vec3>], d: Vec3) -> bool {
    rows.iter().all(|row| {
        row.first()
            .zip(row.last())
            .is_some_and(|(first, last)| (*last - *first).dot(d) > 0.0)
    })
}

/// The control points of the profile curve of `s` over the range `v` at `station` of
/// [`WALL_STATIONS`], and their coordinates' error bound. It splits the whole surface.
fn station_row(s: &BSplineSurface, v: (f64, f64), station: i32) -> Option<(Vec<Vec3>, f64)> {
    #[cfg(test)]
    STATION_ROWS.with(|rows| rows.set(rows.get() + 1));
    let domain = s.natural_uv_domain();
    let (lo, hi) = (domain.min().x, domain.max().x);
    let at = |i: i32| lo + (hi - lo) * f64::from(i) / f64::from(WALL_STATIONS);
    let (rows, slack) = s.piece_points(&Extent2d::from_bounds(
        at(station),
        v.0,
        at(station + 1),
        v.1,
    ))?;
    Some((rows.into_iter().next()?, slack))
}

/// Which way the wall next to the straight wall `s` over `v` leaves it at `corner`, an end of
/// that wall at `station`: the way from the corner to the first control point of the next wall's
/// profile curve that is off the straight wall's line, along `d`, by more than twice the `bound` it
/// is straight to. That point is the curve's leading
/// term there, so the curve starts to that side also where it is tangent to the wall. `None`
/// unless just one wall of `nets` ends within `near` of the corner and leaves the line.
fn leaves_to(
    nets: &[(&BSplineSurface, (f64, f64))],
    s: &BSplineSurface,
    v: (f64, f64),
    station: i32,
    (corner, slack): (&Vec3, f64),
    (d, bound): (Vec3, f64),
    near: f64,
) -> Option<Vec3> {
    let own = station_row(s, v, station)?.0;
    let mut found = None;
    for (net, span) in nets {
        let Some((mut row, off)) = station_row(net, *span, station) else {
            continue;
        };
        if row == own {
            continue;
        }
        let ends_here = |p: Option<&Vec3>| p.is_some_and(|p| (*p - *corner).length() <= near);
        match (ends_here(row.first()), ends_here(row.last())) {
            (true, false) => {}
            (false, true) => row.reverse(),
            (false, false) => continue,
            (true, true) => return None,
        }
        if found.is_some() {
            return None;
        }
        found = Some(row.iter().find_map(|p| {
            let way = *p - *corner;
            let clear = (4.0 * (slack + off)).max(2.0 * bound);
            (square_to(way, d).length() > clear).then_some(way)
        })?);
    }
    found
}

/// Every wall of `nets`: each span along its profile.
fn walls_of(nets: &[BSplineSurface]) -> Result<Vec<(&BSplineSurface, (f64, f64))>> {
    let mut walls = Vec::new();
    for net in nets {
        walls.extend(profile_spans(net)?.into_iter().map(|span| (net, span)));
    }
    Ok(walls)
}

/// Whether every point of `row` lies within `bound` of the line through its ends.
fn is_segment(row: &[Vec3], bound: f64) -> bool {
    let Some((first, last)) = row.first().zip(row.last()) else {
        return false;
    };
    match (*last - *first).length_and_unit() {
        Some((_, d)) => row
            .iter()
            .all(|p| square_to(*p - *first, d).length() <= bound),
        None => row.iter().all(|p| (*p - *first).length() <= bound),
    }
}

/// The one wall of `walls`, other than that with the row `own`, that has an end within `near` of
/// `corner` at `station`.
fn wall_beside<'a>(
    walls: &[(&'a BSplineSurface, (f64, f64))],
    own: &[Vec3],
    station: i32,
    corner: Vec3,
    near: f64,
) -> Option<(&'a BSplineSurface, (f64, f64))> {
    let mut beside = walls.iter().filter(|(net, span)| {
        station_row(net, *span, station).is_some_and(|(row, _)| {
            row.as_slice() != own
                && [row.first(), row.last()]
                    .into_iter()
                    .flatten()
                    .any(|p| (*p - corner).length() <= near)
        })
    });
    let found = beside.next()?;
    beside.next().is_none().then_some(*found)
}

/// The point where two segments cross, on the first: they come within `near` of each other there,
/// more than `near` from all four of their ends. `None` where they do not.
fn segments_cross([p0, p1]: [Vec3; 2], [q0, q1]: [Vec3; 2], near: f64) -> Option<Vec3> {
    let ((length_p, way_p), (length_q, way_q)) = (p1 - p0)
        .length_and_unit()
        .zip((q1 - q0).length_and_unit())?;
    let gap = p0 - q0;
    // The squared sine of their angle, from the cross product: `1 - cos²` rounds to 0 for segments
    // nearly along each other.
    let across = way_p.cross(way_q);
    let apart = across.length_squared();
    if apart <= 0.0 {
        return None;
    }
    // How far along each segment the two lines are nearest.
    let at_p = way_q.cross(gap).dot(across) / apart;
    let at_q = way_p.cross(gap).dot(across) / apart;
    let inside = |at: f64, length: f64| at > near && at < length - near;
    (inside(at_p, length_p)
        && inside(at_q, length_q)
        && (gap + way_p * at_p - way_q * at_q).length() <= near)
        .then_some(p0 + way_p * at_p)
}

/// How thick the piece is that the walls beside a straight wall turn inside out where they cross at
/// `crossing`: the least height of the triangle of that point and the wall's two ends, which is the
/// narrowest gap the triangle fits through.
fn turned_piece([first, last]: [Vec3; 2], crossing: Vec3) -> f64 {
    let (own, to_first, to_last) = (last - first, crossing - first, crossing - last);
    let longest = own.length().max(to_first.length()).max(to_last.length());
    if longest > 0.0 {
        own.cross(to_first).length() / longest
    } else {
        0.0
    }
}

/// How far apart the walls beside a straight wall are, `a` leaving it at its first end and `b` at
/// its last, in the plane with this `normal`: the lesser distance of each one's corner from the
/// other's line. It has the other sign where the two have changed places. `None` where they leave
/// the wall to opposite sides, as at a step.
///
/// The sign does not depend on how far the section has turned. The wall's own width does not tell
/// it: a short wall can swing round without its neighbours changing places.
fn gap_beside([first, last]: [Vec3; 2], [a, b]: [Vec3; 2], normal: Vec3) -> Option<f64> {
    let ((_, way_a), (_, way_b)) = a.length_and_unit().zip(b.length_and_unit())?;
    let own = last - first;
    let (from_a, from_b) = (own.cross(way_a).dot(normal), own.cross(way_b).dot(normal));
    let least = if from_a.abs() < from_b.abs() {
        from_a
    } else {
        from_b
    };
    (from_a * from_b > 0.0).then_some(least)
}

/// Whether the walls on either side of the wall `s` over `v` pass through each other where it turns
/// round. For a wall whose control `rows` are straight but do not all run one way, as when corners
/// are turned or drawn to a few decimals.
///
/// Its width, taken along the longest control row, has both signs across the stations when it
/// turns round. That alone proves nothing (a twisted wall may do it), so the crossing itself is
/// looked for: at one station, the two walls beside it, both straight there, cross away from
/// their ends ([`segments_cross`]). Those are two parts of the built outline with a point in
/// common, so a loft whose walls stay apart is never refused.
///
/// Nor is one where the piece they turn inside out is thinner than [`TURNED_PIECE`]. That piece is
/// the triangle at the crossing. The sides of a slot, nearly along each other, cross only at the
/// moment they change places, and then the whole slot is inside out: so where a crossing was
/// seen, the gap between the two walls is measured too, before and after they change places.
/// Curved walls beside it are not judged.
fn crosses_where_it_turns_round(
    s: &BSplineSurface,
    v: (f64, f64),
    rows: &[Vec<Vec3>],
    nets: &[BSplineSurface],
    (near, bound): (f64, f64),
) -> Result<bool> {
    if !rows.iter().all(|row| is_segment(row, bound)) {
        return Ok(false);
    }
    let Some((_, d)) = rows
        .iter()
        .filter_map(|row| (*row.last()? - *row.first()?).length_and_unit())
        .max_by(|a, b| a.0.total_cmp(&b.0))
    else {
        return Ok(false);
    };
    if keeps_its_way(rows, d) {
        return Ok(false);
    }
    // The longest the wall is at any station, and whether it points each way at some station.
    let mut longest: Option<(f64, i32, Vec<Vec3>)> = None;
    let (mut forward, mut back) = (false, false);
    for station in 0..WALL_STATIONS {
        let Some((row, _)) = station_row(s, v, station) else {
            continue;
        };
        let Some(chord) = row.first().zip(row.last()).map(|(a, b)| *b - *a) else {
            continue;
        };
        forward |= chord.dot(d) > near;
        back |= chord.dot(d) < -near;
        let length = chord.length();
        if longest.as_ref().is_none_or(|(most, ..)| length > *most) {
            longest = Some((length, station, row));
        }
    }
    if !(forward && back) {
        return Ok(false);
    }
    let Some((_, at, own)) = longest else {
        return Ok(false);
    };
    let Some((first, last)) = own.first().zip(own.last()) else {
        return Ok(false);
    };
    let walls = walls_of(nets)?;
    let beside = |corner: &Vec3| wall_beside(&walls, &own, at, *corner, near);
    let Some(((a, a_span), (b, b_span))) = beside(first).zip(beside(last)) else {
        return Ok(false);
    };
    let segment = |net: &BSplineSurface, span: (f64, f64), station: i32| -> Option<[Vec3; 2]> {
        let (row, _) = station_row(net, span, station)?;
        let ends = [*row.first()?, *row.last()?];
        is_segment(&row, bound).then_some(ends)
    };
    // The way a wall with these ends leaves `corner`, the end of this wall it shares.
    let leaving = |[p, q]: [Vec3; 2], corner: Vec3| {
        if (p - corner).length() <= (q - corner).length() {
            q - p
        } else {
            p - q
        }
    };
    // The normal of the sections' plane, seen so that the gap at the station `at` is positive.
    let Some((_, normal)) =
        segment(a, a_span, at).and_then(|wall| d.cross(leaving(wall, *first)).length_and_unit())
    else {
        return Ok(false);
    };
    // Whether a crossing was seen, and the widest gap with the walls beside in their order at the
    // station `at` and with their places changed.
    let mut crossed = false;
    let (mut in_order, mut changed) = (0.0_f64, 0.0_f64);
    for station in 0..WALL_STATIONS {
        let Some(((wall_a, wall_b), own)) = segment(a, a_span, station)
            .zip(segment(b, b_span, station))
            .zip(segment(s, v, station))
        else {
            continue;
        };
        if let Some(crossing) = segments_cross(wall_a, wall_b, near) {
            if turned_piece(own, crossing) >= TURNED_PIECE {
                return Ok(true);
            }
            crossed = true;
        }
        let [first, last] = own;
        let ways = [leaving(wall_a, first), leaving(wall_b, last)];
        let gap = gap_beside(own, ways, normal).unwrap_or(0.0);
        in_order = in_order.max(gap);
        changed = changed.max(-gap);
    }
    Ok(crossed && in_order.min(changed) >= TURNED_PIECE)
}

/// The refusal of a loft whose walls pass through each other.
fn walls_cross() -> SolidError {
    SolidError::invalid_input(OP_SKIN_PRIMITIVE, WALLS_CROSS)
}

/// Refuse the skin when two walls pass through each other where the straight wall between them,
/// a span of `s`, reverses.
///
/// A span is straight, whichever way it points, when the controls of every row lie on lines of
/// one direction ([`straight_along`]), within what a flat wall may stand off its plane
/// ([`wall_flatness`]) or the evaluation's error bound if that is larger: its profile is then that
/// line's direction at every station, also between rows, so it cannot turn but end for end. A
/// twisted wall's rows point different ways and it is left alone. Opposite endpoint orders along
/// that direction at two evaluated stations, each clear of the bound, prove by continuity that its
/// ends meet between them; a control polygon that merely turns back proves nothing. Where they
/// meet, the walls on either side of it leave one point. If both leave to the same side of the
/// line, their order along it swaps there, so they pass through each other. If they leave to
/// opposite sides, as at a step whose corner moves past the wall below it, the outline stays free
/// of crossings and the skin is kept.
///
/// Sections whose corners were typed as rounded numbers put a straight wall's rows further off
/// one direction, by up to [`TYPED_WALL`]. Such a wall is judged alike, by the bound its own rows
/// keep, but its ends then pass each other up to that bound apart across the line. So its
/// neighbours must also leave to the side they left to before (an outline that really turns
/// round takes them to the other side), and a station decides only where the wall is wide enough
/// that the ends' offset cannot undo their order against a neighbour that leaves at a shallow
/// angle. And its neighbours must stand at least [`TURNED_PIECE`] apart before they change places
/// and after ([`gap_beside`]): what rounding turns round by a hair is not refused.
///
/// A span whose rows are straight but not exactly of one direction is also judged by the crossing
/// itself ([`crosses_where_it_turns_round`]): either answer refuses the skin.
fn refuse_crossing_walls(
    k: &Kernel,
    s: &BSplineSurface,
    nets: &[BSplineSurface],
    near: f64,
) -> Result<()> {
    let domain = s.natural_uv_domain();
    let (lo, hi) = (domain.min(), domain.max());
    for (v0, v1) in profile_spans(s)? {
        k.check_cancelled(OP_SKIN_PRIMITIVE)?;
        // With weights constant along each profile row, blending rows cannot
        // move a straight span sideways as its profile parameter changes.
        let Some(net) = s.gw_nurb() else { continue };
        let mut piece = net.clone();
        if v0 > lo.y {
            let Ok((_, right)) = split_srf(&piece, v0, Direction::V) else {
                continue;
            };
            piece = right;
        }
        if v1 < hi.y {
            let Ok((left, _)) = split_srf(&piece, v1, Direction::V) else {
                continue;
            };
            piece = left;
        }
        if !piece.rows().all(|row| {
            row.first()
                .is_some_and(|first| row.iter().all(|p| p.w == first.w))
        }) {
            continue;
        }
        let box_uv = Extent2d::from_bounds(lo.x, v0, hi.x, v1);
        let Some((rows, slack)) = s.piece_points(&box_uv) else {
            continue;
        };
        let exact = (8.0 * slack).max(wall_flatness(near));
        let along = straight_along(&rows, exact);
        if along.is_none_or(|(_, bound)| bound > exact)
            && crosses_where_it_turns_round(s, (v0, v1), &rows, nets, (near, exact))?
        {
            return Err(walls_cross());
        }
        let Some((d, bound)) = along else {
            continue;
        };
        // Between the many knots of a spline section nearly every span is as straight as this: the
        // stations, each a split of the whole surface, are for a wall that can turn round.
        if keeps_its_way(&rows, d) || keeps_its_way(&rows, d * -1.0) {
            continue;
        }
        let typed = bound > exact;
        // The stations with a clear width: the way from the wall's first end to its last, and
        // whether that runs along `d`.
        let mut clear: Vec<(i32, Vec3, bool)> = Vec::new();
        for station in 0..WALL_STATIONS {
            let Some((row, slack)) = station_row(s, (v0, v1), station) else {
                continue;
            };
            let Some((first, last)) = row.first().zip(row.last()) else {
                continue;
            };
            let across = *last - *first;
            let width = across.dot(d);
            if width.abs() > (4.0 * slack).max(bound) {
                clear.push((station, across, width > 0.0));
            }
        }
        if clear.windows(2).all(|pair| match pair {
            [a, b] => a.2 == b.2,
            _ => true,
        }) {
            continue;
        }
        let walls = walls_of(nets)?;
        // The ways the walls beside this one leave it at a clear station.
        let ways = |station: i32| -> Option<[Vec3; 2]> {
            let (row, slack) = station_row(s, (v0, v1), station)?;
            let way = |corner: Option<&Vec3>| {
                leaves_to(
                    &walls,
                    s,
                    (v0, v1),
                    station,
                    (corner?, slack),
                    (d, bound),
                    near,
                )
            };
            Some([way(row.first())?, way(row.last())?])
        };
        // The sides the walls beside this one leave it to at a clear station, square to `d`: `None`
        // where the station does not decide, zero where there is no one wall at each end.
        let sides = |&(station, across, _): &(i32, Vec3, bool)| -> Option<[Vec3; 2]> {
            let Some([a, b]) = ways(station) else {
                return Some([Vec3::ZERO; 2]);
            };
            let offset = square_to(across, d).length();
            let decides = |way: Vec3| {
                offset * way.dot(d).abs() < across.dot(d).abs() * square_to(way, d).length()
            };
            (!typed || (decides(a) && decides(b))).then(|| [square_to(a, d), square_to(b, d)])
        };
        // Each run of stations with the wall one way round, against the run before it.
        let runs: Vec<_> = clear.chunk_by(|a, b| a.2 == b.2).collect();
        for pair in runs.windows(2) {
            k.check_cancelled(OP_SKIN_PRIMITIVE)?;
            let [earlier, later] = pair else { continue };
            let Some([a0, b0]) = earlier.iter().rev().find_map(sides) else {
                continue;
            };
            let Some([a1, b1]) = later.iter().find_map(sides) else {
                continue;
            };
            let same_side = a0.dot(b0) > 0.0 && a1.dot(b1) > 0.0;
            let kept = a0.dot(a1) > 0.0 && b0.dot(b1) > 0.0;
            // The widest gap between the two in a run, in the order they have there.
            let normal = d.cross(a0).length_and_unit().map(|(_, normal)| normal);
            let widest = |run: &[(i32, Vec3, bool)]| {
                let gaps = run.iter().filter_map(|&(station, across, forward)| {
                    let gap = gap_beside([Vec3::ZERO, across], ways(station)?, normal?)?;
                    Some(if forward { gap } else { -gap })
                });
                gaps.fold(0.0, f64::max)
            };
            let seen = || widest(earlier).min(widest(later)) >= TURNED_PIECE;
            if same_side && (!typed || (kept && seen())) {
                return Err(walls_cross());
            }
        }
    }
    Ok(())
}

/// Refuse the skin when its whole outline passes through one point between two sections: circles
/// about one axis whose radius the interpolation takes below zero, a section turned half round
/// against the one before.
///
/// Where every control row of every wall is the first row's shape, moved and scaled by one signed
/// number for the whole outline ([`outline_scales`]), so is the outline at every parameter u
/// across the sections, with a scale that is a mean of the rows' scales and continuous in u. The
/// first section's scale is 1. A place where the outline is turned about its centre, its scale
/// below zero and its size clear of `near` ([`turns_about_a_point`]), therefore has a place before
/// it where the scale is zero: there all walls meet in one point, and the solid is pinched in two.
/// One wall shows it for all, as they share their scales. Rows that are not one shape prove
/// nothing, and their skin is kept.
fn refuse_outline_through_a_point(k: &Kernel, nets: &[BSplineSurface], near: f64) -> Result<()> {
    let mut outline: Option<Vec<f64>> = None;
    for net in nets {
        let Some((scales, size)) = outline_scales(net, near) else {
            return Ok(());
        };
        match &outline {
            None => outline = Some(scales),
            Some(first) => {
                let same = first.len() == scales.len()
                    && first
                        .iter()
                        .zip(&scales)
                        .all(|(a, b)| (a - b).abs() * size <= near);
                if !same {
                    return Ok(());
                }
            }
        }
    }
    // (a mean of positive scales is positive)
    if outline.is_none_or(|scales| scales.iter().all(|&r| r > 0.0)) {
        return Ok(());
    }
    for net in nets {
        if turns_about_a_point(k, net, near)? {
            return Err(SolidError::invalid_input(
                OP_SKIN_PRIMITIVE,
                "loft walls pass through one point between sections: lower the continuity at the ends, space the sections more evenly or add an intermediate section",
            ));
        }
    }
    Ok(())
}

/// The offsets of a control row from its first point.
fn row_shape(row: &[Vec3]) -> Option<Vec<Vec3>> {
    let &first = row.first()?;
    Some(row.iter().map(|&p| p - first).collect())
}

/// The scale that takes the offsets `shape` nearest to `row`, by least squares, and the root of
/// the sum of `shape`'s squares. `None` for a shape of no size.
fn scale_of(shape: &[Vec3], row: &[Vec3]) -> Option<(f64, f64)> {
    let size2: f64 = shape.iter().map(|d| d.dot(*d)).sum();
    if size2.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return None;
    }
    let along: f64 = shape.iter().zip(row).map(|(d, e)| d.dot(*e)).sum();
    Some((along / size2, size2.sqrt()))
}

/// The signed scale of each control row of `s` (a row runs along the profile) against the first
/// row, and the first row's size. `None` unless each row is the first moved and scaled, every
/// point within `near`, and its weights are the first row's times one number, within what moves
/// no point of the row by more than `near`: the row's curve is then the first section's, moved
/// and scaled.
fn outline_scales(s: &BSplineSurface, near: f64) -> Option<(Vec<f64>, f64)> {
    let rational = s.is_rational();
    let net = s.gw_nurb()?;
    let mut rows = net.rows();
    let first = rows.next()?;
    let points = |row: &[CPoint]| row_shape(&row.iter().map(|p| p.to_euclid()).collect::<Vec<_>>());
    let shape = points(first)?;
    let (_, size) = scale_of(&shape, &shape)?;
    let lead = first.first()?.w;
    let mut scales = vec![1.0];
    for row in rows {
        let offsets = points(row)?;
        if offsets.len() != shape.len() {
            return None;
        }
        let (scale, _) = scale_of(&shape, &offsets)?;
        let one_shape = shape
            .iter()
            .zip(&offsets)
            .all(|(d, e)| (*e - *d * scale).length() <= near);
        if !one_shape {
            return None;
        }
        if rational {
            let own = row.first()?.w;
            let reach = offsets.iter().map(|o| o.length()).fold(0.0, f64::max);
            let one_ratio = row
                .iter()
                .zip(first)
                .all(|(p, q)| ((p.w * lead) / (own * q.w) - 1.0).abs() * reach <= near);
            if !one_ratio {
                return None;
            }
        }
        scales.push(scale);
    }
    Some((scales, size))
}

/// The most pieces [`turns_about_a_point`] looks at before it proves nothing.
const TURN_PIECES: usize = 1 << 12;

/// Whether a profile curve of `s` is the first section's turned about a point: its scale against
/// that section below zero, its size clear of `near` and of the rounding.
///
/// The curve at each parameter of a piece of `s` across the sections is a mean of the piece's
/// control rows, so a piece none of whose rows is turned has no turned curve. Any other piece is
/// halved, and its first row, a curve of `s` itself, is looked at. No dip is too narrow to be
/// found. A dip that only just reaches the limit may use up [`TURN_PIECES`]: it proves nothing.
fn turns_about_a_point(k: &Kernel, s: &BSplineSurface, near: f64) -> Result<bool> {
    let domain = s.natural_uv_domain();
    let (lo, hi) = (domain.min(), domain.max());
    let rows_over = |a: f64, b: f64| s.piece_points(&Extent2d::from_bounds(a, lo.y, b, hi.y));
    let Some(first) = rows_over(lo.x, hi.x).and_then(|(rows, _)| row_shape(rows.first()?)) else {
        return Ok(false);
    };
    let mut open = vec![(lo.x, hi.x)];
    let mut looked = 0;
    while let Some((a, b)) = open.pop() {
        k.check_cancelled(OP_SKIN_PRIMITIVE)?;
        looked += 1;
        if looked > TURN_PIECES {
            return Ok(false);
        }
        let Some((rows, slack)) = rows_over(a, b) else {
            return Ok(false);
        };
        let turned = |row: &Vec<Vec3>| {
            row_shape(row)
                .filter(|shape| shape.len() == first.len())
                .and_then(|shape| scale_of(&first, &shape))
                .is_some_and(|(scale, size)| scale * size < -4.0 * near.max(slack))
        };
        if rows.first().is_some_and(turned) {
            return Ok(true);
        }
        let middle = 0.5 * (a + b);
        if a < middle && middle < b && rows.iter().any(turned) {
            open.push((middle, b));
            open.push((a, middle));
        }
    }
    Ok(false)
}

/// [`create_skin_primitive`], also returning which of `curves_3d` each side face was
/// swept from (not upstream: tangency-labs/solidcore#3139). The skin is the one
/// [`create_skin_primitive`] makes, bit for bit.
///
/// The sources are traced through the construction, never matched by geometry
/// ([`crate::primitive::primitive_creation::p3::skin_sources`]): each curve's edge in
/// its profile's planar face, that edge's segment of the loop's joined B-spline, the
/// segment's span of knots, and the knots each side face spans across the sections.
/// [`SkinSources::Traced`] lists each side face, in [`SkinPrimitive::side_faces`]
/// order, with the indices into `curves_3d` of its curves, ascending (profile by
/// profile, and within a profile in the caller's order). The faces split at the
/// skin's knots of continuity G1 or less, judged on the knots: each join of two curves
/// is one, tangent or not (a rounded square's eight curves make eight walls), and a
/// curve with a kink of its own spans several. Open profiles trace as closed ones do,
/// through the segments of each one's joined curve. [`SkinSources::NotTraced`] says why
/// there is no answer (see [`NotTraced`]).
///
/// # Errors
///
/// Those of [`create_skin_primitive`]; the trace adds none.
pub fn create_skin_primitive_with_sources(
    k: &mut Kernel,
    curves_in_each_profile: &[usize],
    curves_3d: &[Option<&Curve>],
    degree: usize,
    cap_ends: bool,
) -> Result<(SkinPrimitive, SkinSources)> {
    create_skin_primitive_with_sources_and_ends(
        k,
        curves_in_each_profile,
        curves_3d,
        degree,
        cap_ends,
        [SkinEnd::Free; 2],
        SkinStarts::default(),
    )
}

/// [`create_skin_primitive_with_sources`] with how the skin leaves its first profile and
/// arrives at its last, as [`create_skin_primitive_with_ends`] takes them (not upstream). With
/// both ends [`SkinEnd::Free`] the skin and its sources are
/// [`create_skin_primitive_with_sources`]'s; `starts` as [`create_skin_primitive_with_ends`]
/// takes it.
///
/// # Errors
///
/// Those of [`create_skin_primitive_with_ends`]; the trace adds none.
pub fn create_skin_primitive_with_sources_and_ends(
    k: &mut Kernel,
    curves_in_each_profile: &[usize],
    curves_3d: &[Option<&Curve>],
    degree: usize,
    cap_ends: bool,
    ends: [SkinEnd; 2],
    starts: SkinStarts,
) -> Result<(SkinPrimitive, SkinSources)> {
    let mut trace = SkinTrace::default();
    let skin = skin_primitive(
        k,
        curves_in_each_profile,
        curves_3d,
        degree,
        cap_ends,
        ends,
        starts,
        Some(&mut trace),
    )?;
    Ok((skin, trace.into_sources()))
}

/// `SmApiCreateSkinPrimitive`, tracing the side faces' curves into `trace` when given.
fn skin_primitive(
    k: &mut Kernel,
    curves_in_each_profile: &[usize],
    curves_3d: &[Option<&Curve>],
    degree: usize,
    cap_ends: bool,
    ends: [SkinEnd; 2],
    starts: SkinStarts,
    trace: Option<&mut SkinTrace>,
) -> Result<SkinPrimitive> {
    let mut skin = spline_skin_primitive(
        k,
        curves_in_each_profile,
        curves_3d,
        degree,
        cap_ends,
        ends,
        starts,
        trace,
    )?;
    // Not upstream: the flat side walls are their planes (WR-782).
    crate::sweep::skin_flat_walls::flat_walls_as_planes(k, &mut skin.brep, &skin.side_faces)?;
    Ok(skin)
}

/// [`skin_primitive`] with every side wall still the B-spline it is made as.
fn spline_skin_primitive(
    k: &mut Kernel,
    curves_in_each_profile: &[usize],
    curves_3d: &[Option<&Curve>],
    degree: usize,
    cap_ends: bool,
    ends: [SkinEnd; 2],
    starts: SkinStarts,
    trace: Option<&mut SkinTrace>,
) -> Result<SkinPrimitive> {
    validate_skin_primitive_inputs(curves_in_each_profile, curves_3d, degree)?;

    let curve_copies = copy_skin_primitive_curves(k, curves_3d)?;

    let mut curves: Vec<Option<Curve>> = curve_copies.into_iter().map(Some).collect();
    let copy_count = curves.len();
    let (brep, (start_faces, side_faces, end_faces)) = PrimitiveModel::build_new(
        k,
        |pc, model| {
            let (mut start, mut side, mut end) = (Vec::new(), Vec::new(), Vec::new());
            let mut transferred = Vec::new();
            let free = ends == [SkinEnd::Free; 2] && starts == SkinStarts::default();
            let status = match trace {
                trace if !free => pc.create_skin_primitive_with_ends(
                    model,
                    PrimitiveModel::MAIN,
                    curves_in_each_profile,
                    &mut curves,
                    0.0,
                    degree,
                    cap_ends,
                    [&mut start, &mut side, &mut end],
                    &mut transferred,
                    ends,
                    starts,
                    trace,
                ),
                None => pc.create_skin_primitive(
                    model,
                    PrimitiveModel::MAIN,
                    curves_in_each_profile,
                    &mut curves,
                    0.0,
                    degree,
                    cap_ends,
                    &mut start,
                    &mut side,
                    &mut end,
                    &mut transferred,
                ),
                Some(t) => pc.create_skin_primitive_traced(
                    model,
                    PrimitiveModel::MAIN,
                    curves_in_each_profile,
                    &mut curves,
                    0.0,
                    degree,
                    cap_ends,
                    [&mut start, &mut side, &mut end],
                    &mut transferred,
                    t,
                ),
            };
            match status {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                // Ownership is indeterminate for copies without a report entry.
                status if transferred.len() != copy_count => {
                    let defect = Failure::new(
                        OP_SKIN_PRIMITIVE,
                        SweepFailure::Defect {
                            why: "create_skin_primitive records each curve copy's owner, or that it stayed with the caller, so every copy has a record",
                        },
                    );
                    return Err(match status {
                        Err(e) => defect.caused_by(e),
                        Ok(()) => defect,
                    }
                    .into_error());
                }
                other => other?,
            }
            Ok((start, side, end))
        },
    )?;
    Ok(SkinPrimitive {
        brep,
        start_faces,
        side_faces,
        end_faces,
    })
}

/// A solid lofted between the matching loops of the face sequence `faces` (each with
/// its B-rep), of degree `degree` in the loft direction (`SmApiCreateSkinFromFaces`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a degree outside `1..=NL_MAXDEG` (NLib's surface
/// evaluators size their basis-function arrays by `NL_MAXDEG`); those of
/// `SmPrimitiveCreation::CreateSkinFromFaces`.
pub fn create_skin_from_faces(
    k: &mut Kernel,
    faces: &[(&Brep, FaceId)],
    degree: usize,
) -> Result<SkinFromFaces> {
    // NLib's surface evaluators size their basis-function stack arrays by
    // NL_MAXDEG, so evaluating a loft of higher degree overflows the stack.
    if !(1..=MAX_DEGREE).contains(&degree) {
        return Err(SolidError::invalid_input(
            OP_SKIN_FROM_FACES,
            "loft degree outside 1 to the largest degree the NURBS routines handle",
        ));
    }
    let (brep, new_faces) = PrimitiveModel::build_new(k, |pc, model| {
        let input = model.add_owner_breps(faces)?;
        let mut new_faces = Vec::new();
        pc.create_skin_from_faces(
            model,
            PrimitiveModel::MAIN,
            &input,
            &[],
            0.0,
            degree,
            &mut new_faces,
        )?;
        Ok(new_faces)
    })?;
    Ok(SkinFromFaces { brep, new_faces })
}

/// The surface extruded from `curve` along `sweep_vector` (`SmApiCreateExtrude`,
/// `SmBSplineSurface::CreateLinearSweep`): linear in u, the curve's parameterisation
/// in v. A 2D curve's NURB is made 3D in place.
///
/// # Errors
///
/// Those of [`BSplineSurface::create_linear_sweep`] (`InvalidInput` for a sweep
/// vector shorter than `SM_EFF_ZERO`).
pub fn create_extrude(curve: &mut BSplineCurve, sweep_vector: Vec3) -> Result<BSplineSurface> {
    BSplineSurface::create_linear_sweep(curve, sweep_vector)
}

/// The surface swept by `curve` along `path` (`SmApiCreateSweep`,
/// `SmBSplineSurface::CreateSweepSurface` without scale curve, not translational,
/// within [`SWEEP_APPROX_TOL`]).
///
/// # Errors
///
/// Those of [`BSplineSurface::create_sweep_surface`].
pub fn create_sweep(curve: &BSplineCurve, path: &BSplineCurve) -> Result<BSplineSurface> {
    let tol = SWEEP_APPROX_TOL;

    BSplineSurface::create_sweep_surface(curve, path, None, false, tol)
}

/// The ruled surface between `curve1` and `curve2` (`SmApiCreateRuledSurface`,
/// `SmBSplineSurface::CreateRuledSurface` with `SM_SP_UNKNOWN`: linear in v).
///
/// # Errors
///
/// Those of [`BSplineSurface::create_ruled_surface`].
pub fn create_ruled_surface(
    curve1: &BSplineCurve,
    curve2: &BSplineCurve,
) -> Result<BSplineSurface> {
    BSplineSurface::create_ruled_surface(curve1, curve2, SurfParamType::Unknown)
}

/// The surface of revolution of `curve` about the axis through `origin` along
/// `axis_dir`, over `angle_deg` degrees (`SmApiCreateSurfaceRevolution`): a copy of
/// the curve is swept rotationally into a B-rep and its surface returned.
///
/// Deviation: the curve is swept whole (`test_continuity: false`). Upstream splits it at
/// every join that is not C1 and G2, makes a face per piece and returns the first, so a
/// profile with such a join (a kink, or two arcs bending opposite ways) gave the
/// surface of its first piece only.
///
/// # Errors
///
/// `InvalidInput` for no curve; errors from the rotational construction or
/// `SM_ERR` if the constructed B-rep has no standalone owned surface.
pub fn create_surface_revolution(
    k: &mut Kernel,
    curve: Option<&BSplineCurve>,
    origin: Point3,
    axis_dir: Vec3,
    angle_deg: f64,
) -> Result<Surface> {
    let Some(curve) = curve else {
        return Err(SolidError::invalid_input(OP_REVOLUTION, "no curve"));
    };

    // Revolve a copy of the input: CreateRotationalSweep consumes the curve
    // (upstream's `SM_ERR` on a failed copy cannot happen: the copy is infallible)
    let curve_copy = Curve::from(curve.copy());
    let mut curves_to_sweep = vec![Some(curve_copy)];

    let (mut brep, ()) = PrimitiveModel::build_new(k, |pc, model| {
        pc.create_partial_rotational_sweep(
            model,
            PrimitiveModel::MAIN,
            &mut curves_to_sweep,
            origin,
            axis_dir,
            angle_deg,
            RepeatedSweepOptions {
                repetitions: 1,
                cap_ends: false,
                test_continuity: false,
            },
        )
    })?;
    // GetSurfaces uses this production model's actual face-owner identities.
    // SmApiSurfaces.cpp:434-442 detaches the first owned surface, rather than
    // making a base or derived copy that could reset its evaluation metadata.
    let face = crate::topology::brep::p1::surface_owners(&brep, None, &|id| {
        crate::topology::loopuse::notify_ref(EntityRef::Face(id))
    })?
    .first()
    .copied()
    .ok_or_else(|| SolidError::sweep(OP_REVOLUTION, SweepFailure::RevolutionSweepsNoFace))?;
    let mut surface = brep.face_mut(face)?.surface.take().ok_or_else(|| {
        SolidError::sweep_defect(
            OP_REVOLUTION,
            "surface_owners lists only faces that own a surface, and the face's was not taken before",
        )
    })?;
    surface.set_owner(None);
    Ok(surface)
}

/// The surface skinned through `profiles` (`SmApiCreateSkin`,
/// `SmBSplineSurface::CreateSkinnedSurface`): not synchronized, the profiles become
/// u isoparameter curves, interpolated (tolerance `0.0`), no rails, an empty
/// derivative-surface array and the default degree 3.
///
/// # Errors
///
/// `InvalidInput` for fewer than two profiles; those of
/// [`BSplineSurface::create_skinned_surface`].
pub fn create_skin(k: &Kernel, profiles: &[BSplineCurve]) -> Result<BSplineSurface> {
    crate::profile::profile_scope!(k, "sweep::skin");
    if profiles.len() < 2 {
        return Err(SolidError::invalid_input(
            OP_SKIN,
            "fewer than two profiles",
        ));
    }

    BSplineSurface::create_skinned_surface(
        k,
        profiles,
        SkinnedSurfaceOptions {
            synchronized: false,
            cross_section_surf_param: SurfParamType::U, // cross sections become U isoparameters
            approx_tol: 0.0,                            // interpolate (not approximate)
            rail1: None,
            rail2: None,
            rail1_used_as_spine_curve: false,
            intersections_with_rails: None,
            deriv_surfs: Some([None, None]), // derivative surfaces
            degree: 3,
            section_params: None,
            homogeneous_spacing: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::primitive::api_curves;

    fn wave(z: f64) -> BSplineCurve {
        let pts = [
            [0.0, 0.0],
            [4.0, 2.0],
            [6.0, -2.0],
            [8.0, 2.0],
            [10.0, 4.0],
            [12.0, 0.0],
        ]
        .map(|[x, y]| Point3::new(x, y, z));
        api_curves::create_curve(&pts).expect("curve")
    }

    #[test]
    fn extrude_and_ruled_succeed() {
        let mut c = wave(0.0);
        let s = create_extrude(&mut c, Vec3::new(0.0, 0.0, 1.0)).expect("extrude");
        assert!(s.gw_nurb().is_some());
        let err = create_extrude(&mut c, Vec3::new(0.0, 0.0, 0.0)).unwrap_err();
        assert!(matches!(err, SolidError::InvalidInput { .. }));
        let r = create_ruled_surface(&wave(0.0), &wave(10.0)).expect("ruled");
        assert!(r.gw_nurb().is_some());
    }

    #[test]
    fn skin_needs_two_profiles() {
        let k = &Kernel::default();
        let one = [api_curves::create_circle(Point3::new(0.0, 0.0, 0.0), 5.0).expect("c")];
        assert!(matches!(
            create_skin(k, &one),
            Err(SolidError::InvalidInput { .. })
        ));
        let three = [0.0, 5.0, 10.0].map(|z| {
            api_curves::create_circle(Point3::new(0.0, 0.0, z), 5.0 - z / 5.0).expect("c")
        });
        assert!(create_skin(k, &three).is_ok());
    }

    /// A wall through two spline sections of different shapes and numbers of points: every span
    /// between its knots is all but straight and keeps its way, so none is measured station by
    /// station (#45282). A wall whose end row runs back is.
    #[test]
    fn only_a_wall_that_can_turn_round_is_measured_at_its_stations() {
        let k = &Kernel::default();
        let section = |points: u32, height: f64, z: f64| {
            let pts: Vec<Point3> = (0..=points)
                .map(|i| {
                    let x = 60.0 * f64::from(i) / f64::from(points);
                    Point3::new(x, height * det::sin(x / 5.0), z)
                })
                .collect();
            api_curves::create_curve(&pts).expect("curve")
        };
        let wall = create_skin(k, &[section(60, 2.0, 0.0), section(47, 1.5, 20.0)]).expect("skin");
        let spans = profile_spans(&wall).expect("spans").len();
        assert!(spans > 60, "{spans}");
        let measured = |wall: &BSplineSurface| {
            STATION_ROWS.with(|rows| rows.set(0));
            refuse_crossing_walls(k, wall, std::slice::from_ref(wall), 1.0e-5)
                .expect("no crossing");
            STATION_ROWS.with(std::cell::Cell::get)
        };
        assert_eq!(measured(&wall), 0);

        let straight = |x0: f64, x1: f64, z: f64| {
            let at = |t: f64| Point3::new(x0 + (x1 - x0) * t / 3.0, 0.0, z);
            api_curves::create_curve(&[at(0.0), at(1.0), at(2.0), at(3.0)]).expect("curve")
        };
        let turning = create_skin(k, &[straight(0.0, 4.0, 0.0), straight(3.0, 1.0, 20.0)]);
        assert!(measured(&turning.expect("skin")) >= 32);
    }

    /// Two segments 1000 long that pass each other halfway, 5e-7 to either side at their ends: an
    /// angle of 1e-9, whose cosine is 1 in double precision. Turned round to run apart from a
    /// common corner, or side by side, they do not cross.
    #[test]
    fn segments_at_a_very_small_angle_cross_halfway() {
        let line = |y0: f64, y1: f64| [Vec3::new(0.0, y0, 0.0), Vec3::new(1000.0, y1, 0.0)];
        let along = line(0.0, 0.0);
        let halfway = Vec3::new(500.0, 0.0, 0.0);
        let crossing = segments_cross(along, line(5e-7, -5e-7), 1e-6);
        assert!(crossing.is_some_and(|p| (p - halfway).length() < 1e-3));
        assert!(segments_cross(along, line(0.0, 1e-6), 1e-6).is_none());
        assert!(segments_cross(along, line(5e-7, 5e-7), 1e-6).is_none());
    }

    /// A wall 6 wide with its neighbours crossing 4 over its middle: the triangle's sides are 6, 5
    /// and 5, its area 12, and its least height 2 * 12 / 6 = 4. Crossing 0.002 over it, it is 0.002
    /// thick, however wide the wall. Neighbours nearly along each other, crossing 1000 off a wall
    /// 0.02 wide: 0.02 thick.
    #[test]
    fn a_turned_piece_is_as_thick_as_its_least_height() {
        let wall = |half: f64| [Vec3::new(0.0, -half, 0.0), Vec3::new(0.0, half, 0.0)];
        for (half, over, thick) in [(3.0, 4.0, 4.0), (3.0, 0.002, 0.002), (0.01, 1000.0, 0.02)] {
            let got = turned_piece(wall(half), Vec3::new(0.0, 0.0, over));
            assert!((got - thick).abs() < 1e-9, "{half} {over}: {got}");
        }
    }

    /// The floor of a slot, 4 wide along x. Its sides straight up are 4 apart. Leaning 3 in 5 to
    /// the right, each corner is 4 * 4 / 5 = 3.2 from the other's line. One side up and one down is
    /// a step, not a slot. With the floor's ends 0.5 past each other the sides have changed places,
    /// 0.5 apart. A floor that swung round, its ends 0.001 past each other and 0.06 apart along the
    /// sides, has its sides 0.001 apart, not 0.06. The first slot turned half round with its section
    /// is still 4 wide.
    #[test]
    fn a_gap_is_measured_square_to_the_walls_beside_and_has_a_sign() {
        let y = Vec3::new(0.0, 1.0, 0.0);
        let lean = Vec3::new(3.0, 4.0, 0.0);
        let gap = |last: [f64; 2], a: Vec3, b: Vec3| {
            let floor = [Vec3::ZERO, Vec3::new(last[0], last[1], 0.0)];
            gap_beside(floor, [a, b], Vec3::new(0.0, 0.0, 1.0))
        };
        let is = |got: Option<f64>, want: f64| got.is_some_and(|g| (g - want).abs() < 1e-12);
        assert!(is(gap([4.0, 0.0], y, y), 4.0));
        assert!(is(gap([4.0, 0.0], lean, lean), 3.2));
        assert!(gap([4.0, 0.0], y, -y).is_none());
        assert!(is(gap([-0.5, 0.0], y, y), -0.5));
        assert!(is(gap([-0.001, 0.06], y, y), -0.001));
        assert!(is(gap([-4.0, 0.0], -y, -y), 4.0));
    }

    #[test]
    fn revolution_and_skin_primitive_validate_and_construct() {
        let o = Point3::new(0.0, 0.0, 0.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert!(matches!(
            create_surface_revolution(&mut Kernel::default(), None, o, x, 180.0),
            Err(SolidError::InvalidInput { .. })
        ));
        let c = wave(0.0);
        let mut revolution_kernel = Kernel::default();
        let surface =
            create_surface_revolution(&mut revolution_kernel, Some(&c), o, x, 180.0).unwrap();
        assert_eq!(surface.owner(), None);
        assert_eq!(
            surface
                .evaluate_point(
                    &revolution_kernel,
                    surface.natural_uv_domain_if_built().min()
                )
                .unwrap(),
            Point3::ZERO,
        );

        // two quadratic spans bending opposite ways meet C1 but not G2 (mirrored
        // normals): the whole profile is revolved, not its first span (upstream returned
        // the surface of [0, 1] only)
        let s_profile = api_curves::create_canonical_curve(&api_curves::CanonicalCurveParams {
            points: &[
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 2.0, 0.0),
                Point3::new(2.0, 1.0, 0.0),
                Point3::new(3.0, 2.0, 0.0),
            ],
            knots: &[0.0, 1.0, 2.0],
            knot_multiplicities: &[3, 1, 3],
            weights: None,
            degree: 2,
            form: crate::nurbs::b_spline_curve::p1::BSplineCurveForm::Unspecified,
        })
        .unwrap();
        let mut s_kernel = Kernel::default();
        let s = create_surface_revolution(&mut s_kernel, Some(&s_profile), o, x, 180.0).unwrap();
        let dom = s.natural_uv_domain_if_built();
        assert_eq!((dom.min().y, dom.max().y), (0.0, 2.0));
        let end = s.evaluate_point(&s_kernel, dom.max()).unwrap();
        assert!((end.x - 3.0).abs() < 1e-9, "{end:?}");
        assert!((det::hypot(end.y, end.z) - 2.0).abs() < 1e-9, "{end:?}");

        let mut k = Kernel::default();
        let a = Curve::from(wave(0.0));
        let b = Curve::from(wave(5.0));
        let ok = [Some(&a), Some(&b)];
        // the skin face is built and stitched (topology.brep_p4)
        let skin = create_skin_primitive(&mut k, &[1, 1], &ok, 3, true).expect("skin");
        assert_eq!(skin.side_faces.len(), 1);
        assert_eq!(skin.brep.edge_list().len(), 4);
        for (counts, degree) in [(&[1usize, 1][..], 0), (&[1, 1], 4), (&[2], 1), (&[1, 0], 1)] {
            assert!(matches!(
                create_skin_primitive(&mut k, counts, &ok, degree, true),
                Err(SolidError::InvalidInput { .. })
            ));
        }
        assert!(matches!(
            create_skin_primitive(&mut k, &[1, 1], &[Some(&a), None], 1, false),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            create_skin_primitive(&mut k, &[1, 2], &ok, 1, false),
            Err(SolidError::InvalidInput { .. })
        ));
        // no faces: no cross sections to skin
        assert!(matches!(
            create_skin_from_faces(&mut k, &[], 3),
            Err(SolidError::InvalidInput { .. })
        ));
    }
}
