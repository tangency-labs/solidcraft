//! Surfacing (overlay, hardfacing) welds: layers laid on faces of a part the user picked
//! ([`surfacing`]), Q37: whole faces or a region of them, a layer thickness, any number of layers,
//! the layer's edges square, run out at 45° or rounded (Q195: rounded by default), and optionally
//! the top laid as bead rows (Q197).
//!
//! SolidCraft's own, as [`crate::weld_spot`] is: every measurement and every body is a kernel call;
//! this module adds the weld's rules and sizes. The `weld.surfacing` command and its storage come
//! with #15131.
//!
//! # The geometry
//!
//! The picked faces are copied out of the part as a sheet and thickened away from the material
//! (`copy_faces`, `thicken`): layer `k` is the part's faces thickened by `k t` less by `(k - 1) t`.
//! A region (a closed sketch on the face, or a loop of picked curves, Q196) is extruded square
//! through the layers and met with them. The outermost layer's edges away from the part are
//! chamfered (`t`, a 45° run-out) or rounded (radius `t`); where the kernel refuses that, they stay
//! square with a notice. Bead rows replace the outermost layer by circular segments `t` high and
//! `width` wide, one every `width (1 - overlap)` across the face, along the face's longest edge or
//! a direction given, met with the smooth layer's room; round a shaft, a bore, a cone or a ball they
//! are rings ([`round`]). Each picked face takes its own rows, joined where the faces meet.
//! The rows can be laid in lengths ([`lengths`], W89), each ending with its own face.
//! Display only: the part is never changed.
//! A floating layer (T79) lays the same rows on a sketch's contour ([`float_rows`]).
//!
//! A region whose outline comes within the surfacing drift tolerance ([`crate::weld_tolerance`],
//! Q190) of the picked faces' edges all round is snapped to the whole faces, with a notice.
//!
//! # Not covered
//!
//! Bead rows on a face neither flat nor turned about an axis, or in a bent tube's bore: a smooth
//! layer there, with a notice.

mod lengths;
mod round;

pub use lengths::RowRead;

use cad_values::{Plane, Region2, Seg2, Vec3};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::record::brep::Curve as RecordCurve;
use solidcraft_kernel::curves as curve;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, FilletTurn, KernelError, affine};

use crate::weld::WeldSettings;
use crate::weld_fillet::Row;
use crate::weld_seam::{add, len, scale, sub};
use crate::weld_spot::positive;
use crate::weld_tolerance::{Deviation, Joint, Level, Sizes};

/// The layer thickness a new surfacing weld opens with when nothing was used before (Q172).
pub const FIRST_THICKNESS: f64 = 3.0;
/// The bead width bead rows open with when nothing was used before (Q197).
pub const FIRST_ROW_WIDTH: f64 = 10.0;
/// The overlap of neighbouring bead rows they open with when nothing was used before (Q197).
pub const FIRST_ROW_OVERLAP: f64 = 0.5;

/// Why a surfacing weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SurfacingRefusal {
    /// Input the weld cannot take: a size, point or count out of range, or sizes the model cannot
    /// hold.
    #[error("{0}")]
    Invalid(&'static str),
    /// The layers would close up on themselves (a bore narrower than they are thick). `fits` is the
    /// thickest that built, for all the layers together.
    // shown rounded down, so the size named builds (SU17: 3.9990234375 is "3.99")
    #[error("layers this thick close up on the picked faces; at most {} mm in all fits", (.fits * 100.0).floor() / 100.0)]
    TooThick { fits: f64 },
    /// The region meets none of the picked faces.
    #[error("the region lies off the picked faces")]
    RegionOff,
    /// The kernel refused a profile's body, in its words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A curve call the kernel refused, in its words.
    #[error(transparent)]
    Curve(#[from] curve::CurveRefused),
    /// A kernel call on a body failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
    /// The rows' lengths leave no gap, or are out of range.
    #[error(transparent)]
    Lengths(#[from] crate::weld_fillet::FilletRefusal),
}

type Result<T> = std::result::Result<T, SurfacingRefusal>;

/// Whether straight bead rows are one prism ([`round::straight`]) or a union of one solid a bead.
/// shortcut: both ways are here until they are timed (`time_bead_rows_both_ways_w526`); then the
/// slower one goes, and this with it.
const ONE_PRISM: bool = false;

#[cfg(not(test))]
fn one_prism() -> bool {
    ONE_PRISM
}

#[cfg(test)]
fn one_prism() -> bool {
    tests::PRISM.get()
}

fn bad<T>(why: &'static str) -> Result<T> {
    Err(SurfacingRefusal::Invalid(why))
}

/// How the layer ends at its edges away from the part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerEdges {
    /// Square to the face.
    Square,
    /// A 45° run-out down to the face.
    RunOut,
    /// Rounded, radius the layer's thickness (the default, Q195).
    Rounded,
}

/// The top laid as bead rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rows {
    /// Each bead's width.
    pub width: f64,
    /// How much of a bead the next one covers, from 0 up to below 1.
    pub overlap: f64,
    /// The rows' direction on a flat face; `None` runs them along its longest edge (Q197), or the
    /// face's own x axis where it has no straight one.
    pub along: Option<[f64; 3]>,
}

/// One surfacing weld's style.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfacingStyle {
    /// Each layer's thickness.
    pub thickness: f64,
    /// How many layers, at least one.
    pub layers: usize,
    pub edges: LayerEdges,
    pub rows: Option<Rows>,
}

/// Where a region of the picked faces lies: closed regions on a plane, seen square to it.
#[derive(Debug, Clone, Copy)]
pub struct SurfacingRegion<'a> {
    pub plane: &'a Plane,
    pub regions: &'a [Region2],
}

/// Something about a surfacing weld the user should know, though it builds.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SurfacingNotice {
    /// The edges asked for were refused by the kernel at every size, in its words (never told); they
    /// stay square.
    EdgesSquare { why: String },
    /// The edges asked `asked` wide were built `laid` wide, the most the layer takes.
    EdgesFitted { asked: f64, laid: f64 },
    /// A picked face takes no bead rows (a freeform one): it has a smooth layer.
    RowsSmooth,
    /// The last `bare` of a round face is too narrow for a bead row to rise on: it is left bare.
    RowsShort { bare: f64 },
    /// The rows' lengths are measured round the widest ring of a cone, a ball or a bend, and are
    /// shorter on the others (W89).
    LengthsAtWidest,
    /// The region came within `within` of the picked faces' edges all round, so the whole faces
    /// were laid.
    RegionSnapped { within: f64 },
}

/// A surfacing weld's layers, innermost first, and what the user should know about them.
#[derive(Debug)]
pub struct Surfacing {
    pub layers: Vec<Body>,
    pub notices: Vec<SurfacingNotice>,
    /// How the bead rows of each picked face that takes them run.
    pub rows: Vec<RowRead>,
}

/// The surfacing weld with `style` on the faces of `part` at `points` (one point on each picked
/// face), cut to `region` where one is given. The part is read, never changed.
///
/// # Errors
/// [`SurfacingRefusal::Invalid`] for no points, a thickness, count, width or overlap out of range;
/// [`SurfacingRefusal::TooThick`] where the layers close up on themselves;
/// [`SurfacingRefusal::RegionOff`]. The errors of the kernel calls otherwise.
pub fn surfacing(
    part: &Body,
    points: &[[f64; 3]],
    region: Option<SurfacingRegion>,
    style: &SurfacingStyle,
    settings: &WeldSettings,
    level: Level,
) -> Result<Surfacing> {
    surfacing_in_lengths(part, points, region, style, None, settings, level)
}

/// [`surfacing`], its bead rows laid in the lengths of `row` where one is given.
///
/// # Errors
/// As [`surfacing`]; [`SurfacingRefusal::Lengths`] for lengths that leave no gap.
pub fn surfacing_in_lengths(
    part: &Body,
    points: &[[f64; 3]],
    region: Option<SurfacingRegion>,
    style: &SurfacingStyle,
    row: Option<&Row>,
    settings: &WeldSettings,
    level: Level,
) -> Result<Surfacing> {
    let t = style.thickness;
    if points.is_empty() || !points.iter().flatten().all(|v| v.is_finite()) {
        return bad("no picked face, or a point that is not finite");
    }
    if !positive(t) || style.layers == 0 || style.layers > 100 {
        return bad("a layer thickness that is not finite and positive, or a layer count not from 1 to 100");
    }
    if let Some(rows) = style.rows {
        check_rows(rows)?;
    }
    let mut notices = Vec::new();
    let lies = if style.rows.is_some() { row_faces(part, points)? } else { Vec::new() };
    if lies.iter().any(|(_, lie)| matches!(lie, Lie::Smooth)) {
        notices.push(SurfacingNotice::RowsSmooth);
    }
    if row.is_some() && lies.iter().any(|(_, lie)| matches!(lie, Lie::Turned(face) if !face.even())) {
        notices.push(SurfacingNotice::LengthsAtWidest);
    }
    // (where no face takes rows, one smooth layer, its edges as asked)
    let rows = style.rows.filter(|_| lies.iter().any(|(_, lie)| !matches!(lie, Lie::Smooth)));
    let mut at = Vec::new();
    for &point in points {
        at.extend(pieces(part, point)?);
    }
    let sheet = solidcraft_kernel::copy_faces(part, &at)?;
    let total = t * style.layers as f64;
    let thick = |d: f64| -> Result<Body> {
        match solidcraft_kernel::thicken(&sheet, d, false) {
            Ok(b) => Ok(b),
            Err(e) => Err(match largest_that_builds(&sheet, d) {
                Some(fits) => SurfacingRefusal::TooThick { fits },
                None => e.into(),
            }),
        }
    };
    let outer = thick(total)?;
    let clip = match region {
        Some(r) => snapped(region_prism(r, &outer)?, &outer, t, settings, level, &mut notices)?,
        None => None,
    };
    let cut = |b: Body| -> Result<Body> {
        match &clip {
            Some(c) => solidcraft_kernel::boolean(&b, c, BoolOp::Intersect)?.ok_or(SurfacingRefusal::RegionOff),
            None => Ok(b),
        }
    };

    // a contour seen square to the flat faces: the rows laid on what it leaves of them end at its walls. Cut to it once
    // more, their walls would lie in its own (W873)
    let square = region.is_some_and(|r| {
        let way: [f64; 3] = r.plane.normal().into();
        (row.is_none() || lies.len() == 1) && lies.iter().all(|(_, lie)| matches!(lie, Lie::Flat { n, .. } if !runs_on(*n, way)))
    });

    let mut layers = Vec::new();
    let mut read = Vec::new();
    let mut below: Option<Body> = None;
    for k in 1..=style.layers {
        let whole = if k == style.layers { outer.clone() } else { thick(t * k as f64)? };
        let reach = cut(whole.clone())?;
        let top = k == style.layers;
        let reach = match (top, rows) {
            (true, Some(rows)) => {
                // (seen at a slant: laid over the whole layer, and only then cut to the contour)
                let over = if square { &reach } else { &whole };
                let (laid, runs) = lay_rows(part, &lies, [&reach, over], [t * (k - 1) as f64, t], rows, row)?;
                read = runs;
                // (rings round a whole shaft stand on the layer below and share nothing with it)
                if let [(_, Lie::Turned(face))] = &lies[..]
                    && face.whole()
                    && clip.is_none()
                {
                    let bare = face.bare(&reach, t * (k - 1) as f64, t, rows)?;
                    notices.extend(bare.map(|bare| SurfacingNotice::RowsShort { bare }));
                    layers.push(laid);
                    break;
                }
                if square { laid } else { cut(laid)? }
            }
            (true, None) if style.edges != LayerEdges::Square => match edged(part, &reach, t, total, style.edges) {
                Ok((b, laid)) => {
                    notices.extend(laid.map(|laid| SurfacingNotice::EdgesFitted { asked: t, laid }));
                    b
                }
                Err(why) => {
                    notices.push(SurfacingNotice::EdgesSquare { why });
                    reach
                }
            },
            _ => reach,
        };
        let layer = match &below {
            Some(b) => solidcraft_kernel::boolean(&reach, b, BoolOp::Cut)?.ok_or(SurfacingRefusal::Invalid("a surfacing layer left empty"))?,
            None => reach.clone(),
        };
        // (every layer so far fills this one's reach: nothing to unite)
        below = Some(reach);
        layers.push(layer);
    }
    Ok(Surfacing { layers, notices, rows: read })
}

/// Refuses bead rows no bead can be laid in.
fn check_rows(rows: Rows) -> Result<()> {
    if !(positive(rows.width) && (0.0..1.0).contains(&rows.overlap)) {
        return bad("a bead width that is not finite and positive, or an overlap below 0 or as wide as the bead");
    }
    Ok(())
}

/// A floating surfacing weld (T79, W89) over the contour `region` of a sketch on `plane`, its top
/// laid as bead `rows`: `layers` layers of `thickness` on the sketch's normal side, or `below` it,
/// innermost first, each a body of its own as on parts. The rows run along the contour's longest
/// straight side, or the sketch's x axis where it has none (a sketched circle), in the lengths of
/// `row` where one is given.
///
/// # Errors
/// [`SurfacingRefusal::Invalid`] for a thickness, count, width or overlap out of range,
/// [`SurfacingRefusal::Lengths`] for lengths that leave no gap; the errors of the kernel calls
/// otherwise.
pub fn float_rows(plane: &Plane, region: &Region2, thickness: f64, layers: usize, rows: Rows, below: bool, row: Option<&Row>) -> Result<Surfacing> {
    if !positive(thickness) || layers == 0 {
        return bad("a layer thickness that is not finite and positive, or no layer");
    }
    check_rows(rows)?;
    let lift = if below { -1.0 } else { 1.0 };
    let slab = |k: usize| {
        let (near, far) = (lift * thickness * k as f64, lift * thickness * (k + 1) as f64);
        solidcraft_kernel::extrude_planar_regions(plane, std::slice::from_ref(region), near.min(far), near.max(far))
    };
    let straight = region.loops().flat_map(|l| &l.segs).filter_map(|seg| match *seg {
        Seg2::Line { a, b } => Some(<[f64; 3]>::from(plane.dir_to_world(b - a))),
        _ => None,
    });
    let along = rows.along.or_else(|| straight.max_by(|p, q| len(*p).total_cmp(&len(*q)))).unwrap_or(plane.x.into());
    let up = scale(plane.normal().into(), lift);
    let top = layers - 1;
    let mut out = (0..top).map(slab).collect::<std::result::Result<Vec<_>, _>>()?;
    let foot = add(plane.origin.into(), scale(up, thickness * top as f64));
    let room = slab(top)?;
    let [_, a] = affine::orthonormal_axes(up, along)?;
    let (laid, read) = lengths::straight(rows_on(foot, up, along, [&room; 2], thickness, rows)?, &room, foot, a, row)?;
    out.push(laid);
    Ok(Surfacing { layers: out, notices: Vec::new(), rows: vec![read] })
}

/// The thickest layer under `d` that `sheet` thickens to, found by halving between a built and a
/// refused thickness twelve times (to `d / 4096`); `None` where none builds. Only a thickness that
/// really built is named (Q150's rule).
fn largest_that_builds(sheet: &Body, d: f64) -> Option<f64> {
    let (mut built, mut refused) = (0.0, d);
    for _ in 0..12 {
        let mid = (built + refused) / 2.0;
        if solidcraft_kernel::thicken(sheet, mid, false).is_ok() {
            built = mid;
        } else {
            refused = mid;
        }
    }
    (built > 0.0).then_some(built)
}

/// `layer`'s edges away from `part` chamfered by `t` or rounded at radius `t`, or at the largest size
/// that builds, then given too (a face narrower than two roundings, B27-7); the kernel's words where
/// it refuses every one. `layer` reaches `total` off the part (every layer up to the top).
fn edged(part: &Body, layer: &Body, t: f64, total: f64, edges: LayerEdges) -> std::result::Result<(Body, Option<f64>), String> {
    let all: Vec<usize> = (0..part.face_count()).collect();
    let mut away = Vec::new();
    for e in layer.edges(t / 100.0).map_err(|e| e.to_string())? {
        // an edge away from the part: its middle as far off the part as the layer reaches (an edge
        // standing on the part has its middle half as far)
        let off = part.closest_to_point(&all, &[], [e.mid.x, e.mid.y, e.mid.z]).map_err(|e| e.to_string())?;
        if off.is_some_and(|c| c.distance > 0.99 * total) {
            away.push(e.mid);
        }
    }
    shaped(layer, away, t, edges)
}

/// The smooth floating `layer` with the edges of its top as `edges` asks, `t` wide: it stands `total` high along `up`
/// on the sketch's plane through `foot`. Also what the user should know, as on parts ([`edged`]).
///
/// # Errors
/// The kernel's, where the layer's edges cannot be read.
pub fn float_edged(layer: Body, foot: [f64; 3], up: [f64; 3], [total, t]: [f64; 2], edges: LayerEdges) -> Result<(Body, Option<SurfacingNotice>)> {
    if edges == LayerEdges::Square {
        return Ok((layer, None));
    }
    let found = layer.edges(t / 100.0)?.into_iter().map(|e| e.mid);
    let away = found.filter(|mid| affine::distance_along(foot, up, (*mid).into()) > 0.99 * total).collect();
    Ok(match shaped(&layer, away, t, edges) {
        Ok((b, laid)) => (b, laid.map(|laid| SurfacingNotice::EdgesFitted { asked: t, laid })),
        Err(why) => (layer, Some(SurfacingNotice::EdgesSquare { why })),
    })
}

/// `layer`'s edges with their middles at `away` as [`edged`] shapes them.
fn shaped(layer: &Body, away: Vec<Vec3>, t: f64, edges: LayerEdges) -> std::result::Result<(Body, Option<f64>), String> {
    // a line its faces run smoothly across has nothing to round, and refused the others with it (a
    // shaft's seam, B27-1)
    let smooth = solidcraft_kernel::smooth_picks(layer, &away).unwrap_or_default();
    let away: Vec<Vec3> = away.into_iter().enumerate().filter(|(i, _)| smooth.get(*i) != Some(&true)).map(|(_, p)| p).collect();
    if away.is_empty() {
        return Ok((layer.clone(), None));
    }
    let made = match edges {
        LayerEdges::Rounded => solidcraft_kernel::fillet(layer, &away, t),
        LayerEdges::RunOut => solidcraft_kernel::chamfer(layer, &away, t),
        LayerEdges::Square => Ok(layer.clone()),
    };
    let why = match made {
        Ok(b) => return Ok((b, None)),
        Err(e) => e.to_string(),
    };
    let hint = solidcraft_kernel::named_fit(&why);
    let fitted = match edges {
        LayerEdges::RunOut => solidcraft_kernel::chamfer_max_why(layer, &away, t, hint),
        _ => solidcraft_kernel::fillet_max_why(layer, &away, t, FilletTurn::default(), hint),
    };
    match fitted.map(|search| search.found) {
        Ok(Some((laid, b))) => Ok((b, Some(laid))),
        _ => Err(why),
    }
}

/// `prism` as the region to cut the layers to, or `None` where it covers the picked faces whole or
/// all but within the surfacing drift tolerance of their edges ([`crate::weld_tolerance`], Q190): then
/// the whole faces are laid, with a notice in the latter case.
///
/// shortcut: a region within the tolerance of the faces' edges along part of its outline only is
/// built as drawn; snap that part too when a reviewer or user asks (needs the outline split).
fn snapped(prism: Body, outer: &Body, t: f64, settings: &WeldSettings, level: Level, notices: &mut Vec<SurfacingNotice>) -> Result<Option<Body>> {
    let Some(rest) = solidcraft_kernel::boolean(outer, &prism, BoolOp::Cut)? else {
        return Ok(None);
    };
    let tol = profiles::zone_tolerance()?;
    let within = settings.tolerance(Joint::Surfacing, Deviation::Drift, Sizes { t, ..Sizes::default() }, level).map_or(tol, |b| b.silent.max(tol));
    let b = prism.exact_bounds()?;
    let mid: [f64; 3] = ((b.min + b.max) / 2.0).into();
    let mut at = Vec::new();
    for f in 0..prism.face_count() {
        if let Some(c) = prism.closest_to_point(&[f], &[], mid)? {
            at.push(Vec3::new(c.to[0], c.to[1], c.to[2]));
        }
    }
    // a trial that cannot grow the region (a hole narrower than the band closes) does not snap it
    let Ok(grown) = solidcraft_kernel::offset_faces(&prism, &at, within) else {
        return Ok(Some(prism));
    };
    if solidcraft_kernel::boolean(&rest, &grown, BoolOp::Cut)?.is_none() {
        notices.push(SurfacingNotice::RegionSnapped { within });
        return Ok(None);
    }
    Ok(Some(prism))
}

/// The prism of `region` standing square to its plane through all of `layers`.
fn region_prism(region: SurfacingRegion, layers: &Body) -> Result<Body> {
    let b = layers.exact_bounds()?;
    let far = cad_geom::space_points::reach_through(b.min, b.max) + 1.0;
    Ok(solidcraft_kernel::extrude_planar_regions(region.plane, region.regions, -far, far)?)
}

/// How a picked face takes bead rows.
enum Lie {
    /// Flat, its normal `n`: straight rows, `along` its longest straight edge.
    Flat { n: [f64; 3], along: [f64; 3] },
    /// Turned about an axis: rings round it.
    Turned(Box<round::Turned>),
    /// Neither: a smooth layer.
    Smooth,
}

/// Face `face` of `part` as one sees it, `face` first: a round one with the pieces of its surface joined to it.
/// The kernel parts it along the line its cylinder or cone closes on, which is no edge of the part: half a shaft
/// clicked took a layer over 125 of its 180 degrees (W567). A flat face is one of its own.
pub(crate) fn whole_face(part: &Body, face: usize) -> Vec<usize> {
    if part.planar_face(face).is_some() { vec![face] } else { solidcraft_kernel::with_same_surface(part, &[face]) }
}

/// Whether face `other` of `part` is face `face` or a piece of its surface joined to it ([`whole_face`]).
pub(crate) fn one_skin(part: &Body, face: usize, other: usize) -> bool {
    face == other || whole_face(part, face).contains(&other)
}

/// The way out of the whole of face `face` of `part` ([`whole_face`]) at `at`; `None` off it.
pub(crate) fn skin_normal(part: &Body, face: usize, at: [f64; 3]) -> solidcraft_kernel::Result<Option<Vec3>> {
    if let Some(out) = part.face_normal_at(face, at.into())? {
        return Ok(Some(out));
    }
    for piece in whole_face(part, face).into_iter().filter(|piece| *piece != face) {
        if let Some(out) = part.face_normal_at(piece, at.into())? {
            return Ok(Some(out));
        }
    }
    Ok(None)
}

/// A point on every piece of the face of `part` picked at `point` ([`whole_face`]), the pick itself first.
fn pieces(part: &Body, point: [f64; 3]) -> Result<Vec<Vec3>> {
    let mut at = vec![Vec3::from(point)];
    // (a mesh body has none: refused where its faces are copied)
    if let Some((_, face)) = part.nearest_face(point.into()) {
        for piece in whole_face(part, face).into_iter().skip(1) {
            let inside = crate::weld_plug::inner_point(part, piece);
            at.push(inside.ok_or(SurfacingRefusal::Invalid("a part of the round face with no point the kernel can read"))?.into());
        }
    }
    Ok(at)
}

/// The faces of `part` picked at `points`, each once, and how each takes bead rows.
fn row_faces(part: &Body, points: &[[f64; 3]]) -> Result<Vec<([f64; 3], Lie)>> {
    let (mut seen, mut found) = (Vec::new(), Vec::new());
    for &point in points {
        let face = picked_face(part, point)?;
        if seen.contains(&face) {
            continue;
        }
        let whole = whole_face(part, face);
        seen.extend(&whole);
        let lie = match part.face_plane_normal(face)? {
            Some(n) => Lie::Flat { n: n.value, along: longest_edge(part, face)? },
            None => round::turned(part, &whole, point)?.map_or(Lie::Smooth, |face| Lie::Turned(Box::new(face))),
        };
        found.push((point, lie));
    }
    Ok(found)
}

/// The outermost layer as bead rows on each of `faces`, standing `base` off them, `t` high, within
/// `room` (the smooth layer, already cut to any region): one body, the rows of two faces that meet
/// running into each other over the edge between them. In the lengths of `row` each face's rows end
/// with it: run on over the next face they would fill its gaps. Also how each face's rows run.
/// Straight rows are placed by `room` and end with the footprint of `whole`: `room`, or the layer not cut yet.
fn lay_rows(
    part: &Body,
    faces: &[([f64; 3], Lie)],
    [room, whole]: [&Body; 2],
    [base, t]: [f64; 2],
    rows: Rows,
    row: Option<&Row>,
) -> Result<(Body, Vec<RowRead>)> {
    let (mut laid, mut read) = (Vec::new(), Vec::new());
    for (point, lie) in faces {
        // with more faces picked: this one's own smooth layer, for what of its rows lies on it
        let own = match faces.len() {
            1 => None,
            _ => Some(solidcraft_kernel::thicken(&solidcraft_kernel::copy_faces(part, &pieces(part, *point)?)?, base + t, false)?),
        };
        let on = own.as_ref().unwrap_or(room);
        let [within, print] = if row.is_some() { [on, own.as_ref().unwrap_or(whole)] } else { [room, whole] };
        let beads = match lie {
            Lie::Flat { n, along } => {
                let (foot, along) = (add(*point, scale(*n, base)), rows.along.filter(|&d| runs_on(*n, d)).unwrap_or(*along));
                let [_, a] = affine::orthonormal_axes(*n, along)?;
                let (beads, run) = lengths::straight(rows_on(foot, *n, along, [within, print], t, rows)?, on, foot, a, row)?;
                read.push(run);
                beads
            }
            Lie::Turned(face) => {
                let (turns, run) = face.turns(part, &whole_face(part, picked_face(part, *point)?), row)?;
                read.push(run);
                face.rows(within, [base, t], rows, own.is_none(), &turns)?
            }
            Lie::Smooth => on.clone(),
        };
        laid.push(match &own {
            Some(own) if row.is_none() => over(beads, own)?,
            _ => beads,
        });
    }
    Ok((lengths::joined(laid)?, read))
}

/// The pieces of `beads` that lie over `own`: rows laid level with one face are met with the layer on
/// every picked face, also on one standing apart from it.
fn over(beads: Body, own: &Body) -> Result<Body> {
    let lumps = beads.lumps()?;
    let mut kept = Vec::new();
    for lump in &lumps {
        if lumps.len() == 1 || solidcraft_kernel::boolean(lump, own, BoolOp::Intersect)?.is_some() {
            kept.push(lump);
        }
    }
    match &kept[..] {
        [] => Ok(beads),
        [one] => Ok((*one).clone()),
        _ => Ok(solidcraft_kernel::union_all(&kept)?),
    }
}

/// Bead rows along `along` lying on the plane through `o` square to `n`, `t` high, over the reach of `room`
/// (the smooth layer they replace), within the footprint of `whole`.
fn rows_on(o: [f64; 3], n: [f64; 3], along: [f64; 3], [room, whole]: [&Body; 2], t: f64, rows: Rows) -> Result<Body> {
    let [_, a] = affine::orthonormal_axes(n, along)?;
    let quarter = affine::rotation([0.0; 3], n, std::f64::consts::FRAC_PI_2)?;
    let s = affine::apply_point(&quarter, a);
    // (measured along the rows and across them: on a plate lying at a slant its box reaches past it, and the
    // first row lay off its edge, another way at every slant, W675)
    let level = affine::inverse(&crate::weld_repeat::frame([a, s, n], o))?;
    let bb = solidcraft_kernel::transform_matrix(room, level)?.exact_bounds()?;
    let ([a0, a1], [s0, s1]) = ([bb.min.x, bb.max.x], [bb.min.y, bb.max.y]);
    let w = rows.width;
    let pitch = w * (1.0 - rows.overlap);
    let count = ((s1 - s0) / pitch - 1e-9).ceil() + 1.0;
    if !count.is_finite() || count > 10_000.0 {
        return bad("bead rows so narrow that the face has too many");
    }
    let length = a1 - a0 + 2.0;
    // (beads that only touch meet in a line, no body between them: the prism joins them, as the rings are)
    if one_prism() || rows.overlap <= 0.0 {
        let from = add(add(o, scale(a, a0 - 1.0)), scale(s, s0));
        return within(&round::straight(from, [a, s, n], [s1 - s0, length], t, rows)?, whole, n, t);
    }
    let mut beads = Vec::new();
    for i in 0..count as usize {
        // the rows after the first are that one, moved over
        if let Some(first) = beads.first() {
            let next = solidcraft_kernel::transform_matrix(first, translation(scale(s, i as f64 * pitch)))?;
            beads.push(next);
            continue;
        }
        let mid = s0 + i as f64 * pitch;
        let p = |off: f64, z: f64| add(add(add(o, scale(a, a0 - 1.0)), scale(s, mid + off)), scale(n, z));
        let arc = curve::arc_through([p(-w / 2.0, 0.0), p(0.0, t), p(w / 2.0, 0.0)])?;
        let mut profile = profiles::curve_pieces(&arc, [0.0, 1.0])?;
        profile.push(Curve::Line { start: p(w / 2.0, 0.0), end: p(-w / 2.0, 0.0) });
        beads.push(profiles::extrude_curves(&profile, a, length, true)?);
    }
    let rows = solidcraft_kernel::union_all(&beads.iter().collect::<Vec<_>>())?;
    within(&rows, whole, n, t)
}

/// `rows`, `t` high along `n`, within the footprint of the smooth layer `room`, however high the beads
/// stand: the layer grown up by `t`.
fn within(rows: &Body, room: &Body, n: [f64; 3], t: f64) -> Result<Body> {
    let tall = solidcraft_kernel::union_all(&[room, &solidcraft_kernel::transform_matrix(room, translation(scale(n, t)))?])?;
    solidcraft_kernel::boolean(rows, &tall, BoolOp::Intersect)?.ok_or(SurfacingRefusal::Invalid("bead rows left empty"))
}

/// The record face of `part` that `point` lies on: the one nearest it.
fn picked_face(part: &Body, point: [f64; 3]) -> Result<usize> {
    let mut best: Option<(f64, usize)> = None;
    for f in 0..part.face_count() {
        if let Some(c) = part.closest_to_point(&[f], &[], point)?
            && best.is_none_or(|(d, _)| c.distance < d)
        {
            best = Some((c.distance, f));
        }
    }
    best.map(|(_, f)| f).ok_or(SurfacingRefusal::Invalid("no face of the part near the picked point"))
}

/// The direction of edge `edge` of `part`; `None` where it is not straight.
pub fn straight_edge(part: &Body, edge: usize) -> Option<[f64; 3]> {
    match part.edge_exact(edge).map(|r| r.curve) {
        Some(RecordCurve::Line { start, end }) => Some(sub(end, start)),
        _ => None,
    }
}

/// Whether rows on a flat face of unit normal `n` can run along `d`: not where that edge stands square on the face.
pub(crate) fn runs_on(n: [f64; 3], d: [f64; 3]) -> bool {
    affine::directed_unit(d).is_some_and(|d| affine::distance_along([0.0; 3], n, d).abs() < 1.0 - 1e-9)
}

/// The direction of the longest straight edge round the flat record face `face` of `part`; the face's
/// own x axis where it has none (a shaft's end).
fn longest_edge(part: &Body, face: usize) -> Result<[f64; 3]> {
    let rim = part.rim_edges(&[face])?;
    let edges = part.edges(1e-3)?;
    let straight = rim.iter().filter_map(|&e| match part.edge_exact(e).map(|r| r.curve) {
        Some(RecordCurve::Line { start, end }) => edges.get(e).map(|info| (info.length, start, end)),
        _ => None,
    });
    let Some((_, p, q)) = straight.max_by(|x, y| x.0.total_cmp(&y.0)) else {
        return Ok(part.planar_face(face).map_or([1.0, 0.0, 0.0], |plane| plane.x.into()));
    };
    Ok(sub(q, p))
}

/// The move by `d`, as a column-major 4 x 4 matrix ([`solidcraft_kernel::transform_matrix`]).
fn translation(d: [f64; 3]) -> [[f64; 4]; 4] {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [d[0], d[1], d[2], 1.0]]
}

#[cfg(test)]
#[path = "weld_surfacing_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
