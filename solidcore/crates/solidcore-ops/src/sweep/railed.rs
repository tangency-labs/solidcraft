//! A loft guided by rails and a blend through ordered cross-sections (#3140): the kernel's
//! [`solidcore::sweep::loft_rails`] and [`solidcore::sweep::section_blend`] behind ops. Ops
//! converts and checks shapes and maps the kernel's refusals; it computes no geometry.

use solidcore::geom::geom_utility::p2::segment_segment_closest_point;
use solidcore::geom::tol::USE_DEFAULT;
use solidcore::sweep::loft_rails::{
    arc_nurbs as kernel_arc_nurbs, loft_rails as kernel_loft_rails,
    loft_rails_space as kernel_loft_rails_space, polyline, RailLoftOptions,
    RailSection as KernelSection, SpaceRailSection as KernelSpaceSection, DEFAULT_MAX_WIRES,
};
use solidcore::sweep::section_blend::{section_blend_surface, EndOrder, SectionFrame};
use solidcore::sweep::stations::RailFit as KernelRailFit;
use solidcore::topology::brep::p3::new_brep;
use solidcore::Vec3;

use super::{making, parse, Curve};
use crate::body::{finish_closed, Body, Expect};
use crate::error::status;
use crate::{Error, Result};
pub use solidcore::sweep::loft_rails::Tolerance;

/// How guide rails size a station (the kernel's [`KernelRailFit`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RailFit {
    /// Evenly, by the distance across to the rail.
    #[default]
    Scale,
    /// Only across to the rail, the other way kept.
    Stretch,
}

/// A section of a railed loft: a point of its plane, the plane's normal and its curves in order.
#[derive(Clone, Debug, PartialEq)]
pub struct RailSection {
    /// A point of the section's plane.
    pub origin: [f64; 3],
    /// The plane's normal.
    pub normal: [f64; 3],
    /// The section's curves, in order; each section's k-th curve pairs with the others' (the
    /// same degree, knots and weights).
    pub curves: Vec<Curve>,
}

/// A section of a railed loft: optionally in a plane (`Some((origin, normal))`) or a 3D curve
/// chain in space (`None`).
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceRailSection {
    /// A point of the section's plane and its normal, or `None` when the section is a 3D curve
    /// chain in space.
    pub plane: Option<([f64; 3], [f64; 3])>,
    /// The section's curves, in order; each section's k-th curve pairs with the others' (the
    /// same degree, knots and weights).
    pub curves: Vec<Curve>,
}

/// How a railed loft is built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailLoft {
    /// How the rails size a station.
    pub fit: RailFit,
    /// The most a guided edge may stray from its rail (finite and positive), a length or a
    /// fraction of the loft's size: the kernel certifies every guided edge within it.
    pub tolerance: Tolerance,
    /// The most wires (sections and stations together) the loft is skinned through: a
    /// resource bound, the kernel's default [`DEFAULT_MAX_WIRES`].
    pub max_wires: usize,
    /// Whether the loft is capped into a solid (the sections closed).
    pub cap: bool,
    /// Whether stations warped along three or more rails lean, as in lofts made before that was
    /// mended ([`RailLoftOptions::leaning_warp`]).
    pub leaning_warp: bool,
    /// Whether the sections and stations are spaced as before tangency-labs/solidcraft#33625
    /// ([`super::LoftOptions::homogeneous_spacing`]).
    pub homogeneous_spacing: bool,
}

impl RailLoft {
    /// A capped loft scaled by its rails, certified within `tolerance`, through at most the
    /// kernel's default wires.
    #[must_use]
    pub const fn new(tolerance: f64) -> Self {
        Self {
            fit: RailFit::Scale,
            tolerance: Tolerance::Absolute(tolerance),
            max_wires: DEFAULT_MAX_WIRES,
            cap: true,
            leaning_warp: false,
            homogeneous_spacing: false,
        }
    }

    /// A capped loft scaled by its rails, certified within `fraction` of the loft's size.
    #[must_use]
    pub const fn relative(fraction: f64) -> Self {
        Self {
            tolerance: Tolerance::Relative(fraction),
            ..Self::new(0.0)
        }
    }
}

/// The loft through `sections` guided by one to sixteen `rails`, skinned cubic, each guided edge
/// certified within `how.tolerance` of its rail ([`solidcore::sweep::loft_rails`]).
///
/// # Errors
/// [`Error::Argument`] for a curve list refused or a count out of range;
/// [`Error::RailPastTolerance`] where the kernel's certificate is not met within
/// `how.max_wires`; the kernel's other refusals ([`Error::Refused`] in its words for input it
/// refuses, else by their status); [`Error::Empty`],
/// [`Error::NotSolid`].
pub fn loft_rails(sections: &[RailSection], rails: &[Curve], how: &RailLoft) -> Result<Body> {
    if !(2..=solidcore::sweep::loft_rails::MAX_SECTIONS).contains(&sections.len())
        || !(1..=solidcore::sweep::loft_rails::MAX_RAILS).contains(&rails.len())
    {
        return Err(Error::Argument);
    }
    let all: Vec<Curve> = sections
        .iter()
        .flat_map(|s| s.curves.iter().cloned())
        .chain(rails.iter().cloned())
        .collect();
    making("loft_rails", |k| {
        let made = match parse(k, &all) {
            Ok(m) => m,
            Err(e) => return Ok(Err(e)),
        };
        let mut at = 0usize;
        let mut kernel_sections = Vec::with_capacity(sections.len());
        for s in sections {
            let n = s.curves.len();
            let Some(curves) = made.curves.get(at..at + n) else {
                return Ok(Err(Error::Argument));
            };
            at += n;
            kernel_sections.push(KernelSection {
                origin: Vec3::new(s.origin[0], s.origin[1], s.origin[2]),
                normal: Vec3::new(s.normal[0], s.normal[1], s.normal[2]),
                curves: curves.iter().collect(),
            });
        }
        let Some(rail_curves) = made.curves.get(at..) else {
            return Ok(Err(Error::Argument));
        };
        let rail_refs: Vec<_> = rail_curves.iter().collect();
        let opts = RailLoftOptions {
            fit: match how.fit {
                RailFit::Scale => KernelRailFit::Scale,
                RailFit::Stretch => KernelRailFit::Stretch,
            },
            closed: how.cap,
            degree: 3,
            cap: how.cap,
            tolerance: how.tolerance,
            max_wires: how.max_wires,
            leaning_warp: how.leaning_warp,
            homogeneous_spacing: how.homogeneous_spacing,
        };
        match kernel_loft_rails(k, &kernel_sections, &rail_refs, &opts) {
            Ok(made) => finish_closed(
                k,
                made.skin.brep,
                if how.cap {
                    Expect::SOLID
                } else {
                    Expect::FACES
                },
            ),
            Err(e) => Ok(Err(refused(e))),
        }
    })
}

/// [`loft_rails`] through sections that may be planar or 3D curve chains in space
/// ([`SpaceRailSection`]).
///
/// # Errors
/// As [`loft_rails`].
pub fn loft_rails_space(
    sections: &[SpaceRailSection],
    rails: &[Curve],
    how: &RailLoft,
) -> Result<Body> {
    if !(2..=solidcore::sweep::loft_rails::MAX_SECTIONS).contains(&sections.len())
        || !(1..=solidcore::sweep::loft_rails::MAX_RAILS).contains(&rails.len())
    {
        return Err(Error::Argument);
    }
    let all: Vec<Curve> = sections
        .iter()
        .flat_map(|s| s.curves.iter().cloned())
        .chain(rails.iter().cloned())
        .collect();
    making("loft_rails", |k| {
        let made = match parse(k, &all) {
            Ok(m) => m,
            Err(e) => return Ok(Err(e)),
        };
        let mut at = 0usize;
        let mut kernel_sections = Vec::with_capacity(sections.len());
        for s in sections {
            let n = s.curves.len();
            let Some(curves) = made.curves.get(at..at + n) else {
                return Ok(Err(Error::Argument));
            };
            at += n;
            kernel_sections.push(KernelSpaceSection {
                plane: s
                    .plane
                    .map(|(o, n)| (Vec3::new(o[0], o[1], o[2]), Vec3::new(n[0], n[1], n[2]))),
                curves: curves.iter().collect(),
            });
        }
        let Some(rail_curves) = made.curves.get(at..) else {
            return Ok(Err(Error::Argument));
        };
        let rail_refs: Vec<_> = rail_curves.iter().collect();
        let opts = RailLoftOptions {
            fit: match how.fit {
                RailFit::Scale => KernelRailFit::Scale,
                RailFit::Stretch => KernelRailFit::Stretch,
            },
            closed: how.cap,
            degree: 3,
            cap: how.cap,
            tolerance: how.tolerance,
            max_wires: how.max_wires,
            leaning_warp: how.leaning_warp,
            homogeneous_spacing: how.homogeneous_spacing,
        };
        match kernel_loft_rails_space(k, &kernel_sections, &rail_refs, &opts) {
            Ok(made) => finish_closed(
                k,
                made.skin.brep,
                if how.cap {
                    Expect::SOLID
                } else {
                    Expect::FACES
                },
            ),
            Err(e) => Ok(Err(refused(e))),
        }
    })
}

/// Every column of a loft's section curves (`columns[k][s]`, curve `k` of section `s`, a column's
/// curves on one degree and knots) with the spans a warp by `rails` guide rails moves, each curve
/// the same curve ([`solidcore::sweep::loft_rails::refine_for_rails`]): for an application that
/// makes a loft's stations and warps them along three or more rails ([`warp_rail_station`]).
///
/// # Errors
/// [`Error::Refused`] in the kernel's words for a curve not valid or a column whose curves do
/// not pair.
pub fn refine_for_rails(
    columns: &[Vec<super::LoftCurve>],
    rails: usize,
) -> Result<Vec<Vec<super::LoftCurve>>> {
    solidcore::sweep::loft_rails::refine_for_rails(columns, rails).map_err(refused)
}

/// A loft station's curves moved so that the points three or more guide rails guide land on
/// them, as the kernel's railed loft warps its own stations
/// ([`solidcore::sweep::loft_rails::warp_rail_station`]): `pairs` holds each guided point, at
/// wire parameter `gs` (a curve's index plus the fraction of its parameter range), with its
/// rail's point; `normal` is the station's plane's normal, `size` the loft's size and `leaning`
/// [`RailLoft::leaning_warp`].
///
/// # Errors
/// [`Error::Refused`] in the kernel's words: counts that disagree, a value not finite, rails
/// along one line or too close together to follow.
pub fn warp_rail_station(
    station: &[super::LoftCurve],
    gs: &[f64],
    pairs: &[([f64; 3], [f64; 3])],
    normal: [f64; 3],
    size: f64,
    leaning: bool,
) -> Result<Vec<super::LoftCurve>> {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let pairs: Vec<(Vec3, Vec3)> = pairs.iter().map(|(p, q)| (v(*p), v(*q))).collect();
    solidcore::sweep::loft_rails::warp_rail_station(station, gs, &pairs, v(normal), size, leaning)
        .map_err(refused)
}

/// A plane a railed loft's stations keep: a point of it and its unit normal
/// ([`solidcore::sweep::loft_rails::side_planes::SidePlane`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidePlane {
    /// A point of the plane.
    pub origin: [f64; 3],
    /// Its unit normal.
    pub normal: [f64; 3],
}

/// The planes a loft's stations keep, as the kernel's railed loft finds them
/// ([`solidcore::sweep::loft_rails::loft_side_planes`]): a side whose edge lies in one plane in
/// every section, kept when one of one or two rails lies in it. `columns[k][s]` is curve
/// `k` of section `s` (a column's curves on one degree and knots), `rails` each guide rail's
/// control points, `size` the loft's size (the diagonal of its sections' control points). For an
/// application that makes a loft's stations and moves them with [`move_rail_station`]. It never
/// refuses a loft: a curve not valid or a value not finite keeps no plane.
#[must_use]
pub fn loft_side_planes(
    columns: &[Vec<super::LoftCurve>],
    rails: &[Vec<[f64; 3]>],
    size: f64,
) -> Vec<SidePlane> {
    let v = |p: &[f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let rails: Vec<Vec<Vec3>> = rails.iter().map(|r| r.iter().map(v).collect()).collect();
    let arr = |p: Vec3| [p.x, p.y, p.z];
    solidcore::sweep::loft_rails::loft_side_planes(columns, &rails, size)
        .into_iter()
        .map(|p| SidePlane {
            origin: arr(p.origin),
            normal: arr(p.normal),
        })
        .collect()
}

/// A loft station's curves moved so that the points one or two guide rails guide land on them,
/// as the kernel's railed loft moves its own stations
/// ([`solidcore::sweep::loft_rails::move_rail_station`]): `pairs` holds each guided point with
/// its rail's point, `middle` is the station's middle (its curves' centroid by length), `dir` the
/// loft's unit direction there, `size` the loft's size, `planes` the planes the loft keeps
/// ([`loft_side_planes`]).
///
/// # Errors
/// [`Error::Refused`] in the kernel's words: a value not finite, a direction or a plane's normal
/// not of unit length, planes in more than two directions, rails through the station's middle
/// or meeting. A station whose rails ask sizes that cannot keep every plane and land the guided
/// points (the rails crossing one, a way the chord does not run, two almost parallel planes
/// sized apart, a move whose rounding would pass the loft's tolerance), decided from the
/// geometry before the move is built, is turned, as without them.
pub fn move_rail_station(
    station: &[super::LoftCurve],
    pairs: &[([f64; 3], [f64; 3])],
    middle: [f64; 3],
    dir: [f64; 3],
    fit: RailFit,
    size: f64,
    planes: &[SidePlane],
) -> Result<Vec<super::LoftCurve>> {
    use solidcore::sweep::loft_rails::side_planes::SidePlane as KernelPlane;
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let pairs: Vec<(Vec3, Vec3)> = pairs.iter().map(|(p, q)| (v(*p), v(*q))).collect();
    let planes: Vec<KernelPlane> = planes
        .iter()
        .map(|p| KernelPlane {
            origin: v(p.origin),
            normal: v(p.normal),
        })
        .collect();
    let fit = match fit {
        RailFit::Scale => KernelRailFit::Scale,
        RailFit::Stretch => KernelRailFit::Stretch,
    };
    solidcore::sweep::loft_rails::move_rail_station(
        station,
        &pairs,
        v(middle),
        v(dir),
        fit,
        size,
        &planes,
    )
    .map_err(refused)
}

/// The unit normal along which a railed loft's span advances from one section's plane to the
/// next's, each a point and unit normal of the plane
/// ([`solidcore::sweep::loft_rails::span_normal`]): `None` where the planes are not parallel or
/// are one plane within `tol`.
#[must_use]
pub fn loft_span_normal(
    from: ([f64; 3], [f64; 3]),
    to: ([f64; 3], [f64; 3]),
    tol: f64,
) -> Option<[f64; 3]> {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let plane = |(p, n): ([f64; 3], [f64; 3])| (v(p), v(n));
    solidcore::sweep::loft_rails::span_normal(plane(from), plane(to), tol).map(|n| [n.x, n.y, n.z])
}

pub use solidcore::sweep::loft_rails::Fold as LoftFold;

/// Whether a span's sections and stations (`rows`, in order) go back along `normal` anywhere by
/// more than `tol`, as far as it is proven ([`solidcore::sweep::loft_rails::folds_back`]).
///
/// # Errors
/// [`Error::Refused`] in the kernel's words for a curve not valid.
pub fn loft_stations_fold_back(
    rows: &[Vec<super::LoftCurve>],
    normal: [f64; 3],
    tol: f64,
) -> Result<LoftFold> {
    let normal = Vec3::new(normal[0], normal[1], normal[2]);
    solidcore::sweep::loft_rails::folds_back(rows, normal, tol).map_err(refused)
}

/// A guide rail through `points` in order: solidcore's [`polyline`] (a degree-1 curve through
/// them, its knots spaced as the points are in order), as ops' [`Curve::Nurbs`] with unit weights.
///
/// # Errors
/// [`Error::Argument`] for fewer than two points or one not finite (solidcore's refusal).
pub fn polyline_rail(points: &[[f64; 3]]) -> Result<Curve> {
    let v: Vec<Vec3> = points.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    let rail = polyline(&v).map_err(refused)?;
    let base = rail.b_spline_base().ok_or(Error::Argument)?;
    let degree = base.degree().map_err(refused)?;
    let (unique, mult) = base.knots(None).map_err(refused)?;
    let knots: Vec<f64> = unique
        .iter()
        .zip(&mult)
        .flat_map(|(u, m)| std::iter::repeat_n(*u, *m))
        .collect();
    let (cp, weights) = base.control_polygon().map_err(refused)?;
    let points = cp
        .iter()
        .enumerate()
        .map(|(i, q)| [q.x, q.y, q.z, weights.get(i).copied().unwrap_or(1.0)])
        .collect();
    Ok(Curve::Nurbs {
        degree,
        points,
        knots,
    })
}

/// A 3D circular arc from `start` about `center` and `axis` turning by `sweep` radians as a
/// clamped rational quadratic NURBS curve on `[0, 1]`: `(knots, ctrl)` where each control point
/// is homogeneous `[x * w, y * w, z * w, w]` ([`solidcore::sweep::loft_rails::arc_nurbs`]).
///
/// # Errors
/// [`Error::Argument`] for a non-finite coordinate or sweep; the kernel's refusal otherwise.
pub fn arc_nurbs(
    start: [f64; 3],
    center: [f64; 3],
    axis: [f64; 3],
    sweep: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>)> {
    if ![start, center, axis]
        .iter()
        .flatten()
        .all(|x| x.is_finite())
        || !sweep.is_finite()
    {
        return Err(Error::Argument);
    }
    let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    kernel_arc_nurbs(v(start), v(center), v(axis), sweep).map_err(refused)
}

/// Closest normalised parameter on segment `[a0, a1]` to segment `[b0, b1]` and the distance
/// between them ([`solidcore::geom::geom_utility::p2::segment_segment_closest_point`]).
///
/// # Errors
/// [`Error::Argument`] for a non-finite coordinate; the kernel's refusal otherwise.
pub fn segment_segment_closest(
    a0: [f64; 3],
    a1: [f64; 3],
    b0: [f64; 3],
    b1: [f64; 3],
) -> Result<(f64, f64)> {
    if ![a0, a1, b0, b1].iter().flatten().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    let hits = segment_segment_closest_point(v(a0), v(a1), v(b0), v(b1), 0.0).map_err(status)?;
    if hits.count == 0 {
        return Err(Error::Argument);
    }
    let [s, _] = hits.params1;
    let [d, _] = hits.distances;
    Ok((s, d))
}

/// The continuity a blend holds at an end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Continuity {
    /// Position.
    #[default]
    G0,
    /// And tangent direction.
    G1,
    /// And curvature.
    G2,
    /// And change of curvature.
    G3,
}

/// One station of a blend's cross-section: its point and, at the first and last section, how
/// the blend leaves it ([`solidcore::sweep::section_blend::SectionFrame`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlendFrame {
    /// The point.
    pub p: [f64; 3],
    /// The direction the blend leaves in (at the last section, back into the blend).
    pub leave: [f64; 3],
    /// The curvature vector along `leave`.
    pub bend: [f64; 3],
    /// The arc-length derivative of `bend` along `leave`.
    pub bend_change: [f64; 3],
}

/// A sheet of one face: the blend surface through `sections` (each a cross-section of the same
/// stations, in order), holding `orders[0]` at the first and `orders[1]` at the last, `crown`
/// how fast it leaves each ([`solidcore::sweep::section_blend`]). The face keeps its
/// definition.
///
/// # Errors
/// [`Error::Argument`] for a frame not finite; the kernel's refusals ([`Error::Refused`] in its
/// words for input it refuses, else by their status);
/// [`Error::Empty`].
pub fn loft_blend(
    sections: &[Vec<BlendFrame>],
    orders: [Continuity; 2],
    crown: [f64; 2],
) -> Result<Body> {
    blend_sheet(kernel_sections(sections), orders.map(end_order), crown)
}

/// [`loft_blend`] in strips side by side along the cross-sections, `strips[j][i]` being section
/// `i` of strip `j`: a sheet of one face for each, in order. A strip starts at the stations the
/// one before it ends at, so neighbours have the same side curve and sew along it.
///
/// # Errors
/// Those of [`loft_blend`]; [`Error::Refused`] for strips that do not carry on from one another
/// where they meet ([`solidcore::sweep::section_blend::share_corners`], to the kernel's default
/// angle).
pub fn loft_blend_strips(
    strips: &[Vec<Vec<BlendFrame>>],
    orders: [Continuity; 2],
    crown: [f64; 2],
) -> Result<Vec<Body>> {
    let orders = orders.map(end_order);
    let mut frames: Vec<_> = strips.iter().map(|s| kernel_sections(s)).collect();
    let angle = solidcore::nurbs::crv_common::DEFAULT_ANGLE_TOL;
    solidcore::sweep::section_blend::share_corners(&mut frames, orders, angle).map_err(status)?;
    frames
        .into_iter()
        .map(|f| blend_sheet(f, orders, crown))
        .collect()
}

/// The frames of a blend's cross-sections as the kernel's.
fn kernel_sections(sections: &[Vec<BlendFrame>]) -> Vec<Vec<SectionFrame>> {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    sections
        .iter()
        .map(|s| {
            s.iter()
                .map(|f| SectionFrame {
                    p: v(f.p),
                    leave: v(f.leave),
                    bend: v(f.bend),
                    bend_change: v(f.bend_change),
                })
                .collect()
        })
        .collect()
}

const fn end_order(c: Continuity) -> EndOrder {
    match c {
        Continuity::G0 => EndOrder::G0,
        Continuity::G1 => EndOrder::G1,
        Continuity::G2 => EndOrder::G2,
        Continuity::G3 => EndOrder::G3,
    }
}

/// The sheet of one face of a blend through `frames`.
fn blend_sheet(
    frames: Vec<Vec<SectionFrame>>,
    orders: [EndOrder; 2],
    crown: [f64; 2],
) -> Result<Body> {
    making("loft_blend", |k| {
        let surface = match section_blend_surface(frames, orders, crown) {
            Ok(s) => s,
            Err(e) => return Ok(Err(status(e))),
        };
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
        if let Err(e) =
            solidcore::blend::fillet_executive::api::create_face_from_surface(k, &mut b, &surface)
        {
            return Ok(Err(status(e)));
        }
        b.refresh_cached_topology();
        finish_closed(k, b, Expect::FACES)
    })
}

/// The kernel's refusal of a railed loft as ops' error.
pub(super) fn refused(e: solidcore::SolidError) -> Error {
    use solidcore::error::sweep::SweepFailure;
    use solidcore::error::Reason;
    if let solidcore::SolidError::Failed(f) = &e {
        if let Reason::Sweep(SweepFailure::RailPastStationCap {
            asked,
            reached,
            wires,
        }) = f.reason
        {
            return Error::RailPastTolerance {
                asked,
                reached,
                wires,
            };
        }
    }
    status(e)
}

/// The frames of a cross-section that is the edge chain `edges` (indices into the body's edge
/// list, in order, each sharing a vertex with the next) of `body`, at `stations` stations of
/// even arc length, leaving along `leave` ([`solidcore::sweep::section_blend::section_frames`]):
/// a section for [`loft_blend`]. `min_in_plane` is the least share of `leave` the support
/// face's tangent plane keeps (SolidCraft's is 0.2).
///
/// # Errors
/// [`Error::Argument`] for an edge index not in the body; the kernel's refusals
/// ([`Error::Refused`] in its words for input it refuses, else by their status).
pub fn section_frames(
    body: &Body,
    edges: &[usize],
    leave: [f64; 3],
    stations: usize,
    min_in_plane: f64,
) -> Result<Vec<BlendFrame>> {
    let parts = [[0.0, 1.0]];
    section_frames_ordered(body, None, edges, leave, stations, min_in_plane, &parts)?
        .pop()
        .ok_or(Error::Argument)
}

/// [`section_frames`] with `edges` as indices into the body's record through `order` (its
/// record's [`crate::Order`]), or into the body's own edge list without one, on each of the
/// `parts` of the chain, a part running between two shares of its length (0 to 1 for all of it)
/// ([`solidcore::sweep::section_blend::section_frames_in_parts`]).
///
/// # Errors
/// As [`section_frames`]; [`Error::Refused`] for a part that is not in the chain.
pub fn section_frames_ordered(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    leave: [f64; 3],
    stations: usize,
    min_in_plane: f64,
    parts: &[[f64; 2]],
) -> Result<Vec<Vec<BlendFrame>>> {
    use solidcore::sweep::section_blend::{section_frames_in_parts as kernel_frames, FrameOptions};
    crate::session::read_body("section_frames", body, |k, b| {
        let Some(chain) = chain_edges(b, order, edges) else {
            return Ok(Err(Error::Argument));
        };
        let opts = FrameOptions {
            stations,
            min_in_plane,
        };
        Ok(
            match kernel_frames(
                k,
                b,
                &chain,
                Vec3::new(leave[0], leave[1], leave[2]),
                &opts,
                parts,
            ) {
                Ok(parts) => Ok(parts.iter().map(|p| blend_frames(p)).collect()),
                Err(e) => Err(status(e)),
            },
        )
    })?
}

/// The frames of a cross-section given by its points in order (the polyline through them), at
/// `stations` stations of even arc length, leaving along `leave` with no bend
/// ([`solidcore::sweep::section_blend::point_frames`]): a section for [`loft_blend`] with no
/// face behind it, such as a sketch's chain.
///
/// # Errors
/// The kernel's refusals ([`Error::Refused`] in its words: stations out of range, a point or
/// `leave` not finite, a chain of no length).
pub fn point_frames(
    points: &[[f64; 3]],
    leave: [f64; 3],
    stations: usize,
) -> Result<Vec<BlendFrame>> {
    point_frames_between(points, leave, stations, [0.0, 1.0])
}

/// [`point_frames`] on the part of the chain `between` two shares of its length
/// ([`solidcore::sweep::section_blend::point_frames_between`]).
///
/// # Errors
/// As [`point_frames`]; [`Error::Refused`] for a part that is not in the chain.
pub fn point_frames_between(
    points: &[[f64; 3]],
    leave: [f64; 3],
    stations: usize,
    between: [f64; 2],
) -> Result<Vec<BlendFrame>> {
    use solidcore::sweep::section_blend::point_frames_between as kernel_frames;
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let points: Vec<Vec3> = points.iter().map(|&p| v(p)).collect();
    match kernel_frames(&points, v(leave), stations, between) {
        Ok(frames) => Ok(frames
            .into_iter()
            .map(|f| BlendFrame {
                p: arr(f.p),
                leave: arr(f.leave),
                bend: arr(f.bend),
                bend_change: arr(f.bend_change),
            })
            .collect()),
        Err(e) => Err(status(e)),
    }
}

/// The frames of a cross-section held by position alone (an interior section, or an end at G0):
/// the chain of edges `edges` of `body` at the stations [`section_frames`] puts on it, one frame
/// at each, leaving along `leave` made a unit vector, with no bend
/// ([`solidcore::sweep::section_blend::section_positions`]). No face is read.
///
/// # Errors
/// [`Error::Argument`] for an edge index off the body; the kernel's refusals ([`Error::Refused`]
/// in its words: stations out of range, `leave` not finite or of no length, a chain that is
/// empty or does not join).
pub fn section_positions(
    body: &Body,
    edges: &[usize],
    leave: [f64; 3],
    stations: usize,
) -> Result<Vec<BlendFrame>> {
    section_positions_ordered(body, None, edges, leave, stations, &[[0.0, 1.0]])?
        .pop()
        .ok_or(Error::Argument)
}

/// [`section_positions`] with `edges` as indices into the body's record through `order` (its
/// record's [`crate::Order`]), or into the body's own edge list without one, on each of the
/// `parts` of the chain, as [`section_frames_ordered`] takes them.
///
/// # Errors
/// As [`section_positions`]; [`Error::Refused`] for a part that is not in the chain.
pub fn section_positions_ordered(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    leave: [f64; 3],
    stations: usize,
    parts: &[[f64; 2]],
) -> Result<Vec<Vec<BlendFrame>>> {
    use solidcore::sweep::section_blend::section_positions_in_parts as kernel_positions;
    crate::session::read_body("section_positions", body, |k, b| {
        let Some(chain) = chain_edges(b, order, edges) else {
            return Ok(Err(Error::Argument));
        };
        Ok(
            match kernel_positions(
                k,
                b,
                &chain,
                Vec3::new(leave[0], leave[1], leave[2]),
                stations,
                parts,
            ) {
                Ok(parts) => Ok(parts.iter().map(|p| blend_frames(p)).collect()),
                Err(e) => Err(status(e)),
            },
        )
    })?
}

/// Where the edge chain `edges` of `body` (as in [`section_frames_ordered`]) passes from one
/// support face to the next, as shares of its length
/// ([`solidcore::sweep::section_blend::face_breaks`]): empty when one face bounds all of it.
///
/// # Errors
/// [`Error::Argument`] for an edge index off the body; the kernel's refusals.
pub fn face_breaks_ordered(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> Result<Vec<f64>> {
    crate::session::read_body("face_breaks", body, |k, b| {
        let Some(chain) = chain_edges(b, order, edges) else {
            return Ok(Err(Error::Argument));
        };
        Ok(solidcore::sweep::section_blend::face_breaks(k, b, &chain).map_err(status))
    })?
}

/// The edges `edges` names: indices into the body's record through `order`, or into the body's own
/// edge list without one. `None` for an index off the body.
fn chain_edges(
    b: &solidcore::topology::Brep,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> Option<Vec<solidcore::topology::EdgeId>> {
    let list = b.edge_list();
    let at = |&i: &usize| match order {
        Some(order) => crate::order::edge(order, i).ok(),
        None => list.get(i).copied(),
    };
    edges.iter().map(at).collect()
}

/// The kernel's frames as this crate's.
fn blend_frames(frames: &[SectionFrame]) -> Vec<BlendFrame> {
    let arr = |v: Vec3| [v.x, v.y, v.z];
    frames
        .iter()
        .map(|f| BlendFrame {
            p: arr(f.p),
            leave: arr(f.leave),
            bend: arr(f.bend),
            bend_change: arr(f.bend_change),
        })
        .collect()
}

pub use solidcore::sweep::section_blend::{
    STRIPS_BEND_APART, STRIPS_BEND_CHANGE_APART, STRIPS_LEAVE_APART,
};

/// Where to cut the cross-sections of a blend into strips, for each section its parts in strip
/// order ([`solidcore::sweep::section_blend::strip_parts`]).
pub fn strip_parts(breaks: [&[f64]; 2], turned: &[bool]) -> Vec<Vec<[f64; 2]>> {
    solidcore::sweep::section_blend::strip_parts(breaks, turned)
}

/// Which open cross-sections of a blend to turn round so that each runs the way the one before
/// it does, given each one's first and last point in the blend's order
/// ([`solidcore::sweep::section_blend::open_section_turns`]): `true` for a section whose frames
/// the caller reverses before [`loft_blend`].
///
/// # Errors
/// [`Error::Argument`] for an end not finite; [`Error::Unsupported`] for a closed section (its
/// ends within the kernel's zone tolerance), whose winding and seam a turn does not match.
pub fn open_section_turns(ends: &[[[f64; 3]; 2]]) -> Result<Vec<bool>> {
    use solidcore::sweep::section_blend::open_section_turns as kernel_turns;
    if !ends.iter().flatten().flatten().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let ends: Vec<[Vec3; 2]> = ends.iter().map(|&[s, e]| [v(s), v(e)]).collect();
    crate::session::run("open_section_turns", |k| {
        Ok(kernel_turns(k, &ends).map_err(status))
    })?
}
