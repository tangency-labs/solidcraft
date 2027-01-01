//! A loft guided by rails and a blend through ordered cross-sections (#3140): the kernel's
//! [`solidcore::sweep::loft_rails`] and [`solidcore::sweep::section_blend`] behind ops. Ops
//! converts and checks shapes and maps the kernel's refusals; it computes no geometry.

use std::collections::BTreeMap;

use solidcore::geom::geom_utility::p2::segment_segment_closest_point;
use solidcore::geom::tol::USE_DEFAULT;
use solidcore::surface::surface::Surface;
use solidcore::sweep::loft_rails::{
    arc_nurbs as kernel_arc_nurbs, loft_rails as kernel_loft_rails,
    loft_rails_space as kernel_loft_rails_space, polyline,
    scale_rails_pass as kernel_scale_rails_pass, RailLoftOptions, RailSection as KernelSection,
    SpaceRailSection as KernelSpaceSection, DEFAULT_MAX_WIRES,
};
use solidcore::sweep::section_blend::{
    section_blend_surface, ClosedSection as KernelLoop, EndOrder, Pairing, SectionFrame,
    MAX_STATIONS,
};
use solidcore::sweep::stations::RailFit as KernelRailFit;
use solidcore::topology::brep::p3::new_brep;
use solidcore::topology::{Brep, FaceId};
use solidcore::Vec3;

use super::{making, parse, Curve, LoftEnd, Out, Traced};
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
    /// How the loft leaves its first section and arrives at its last, as
    /// [`super::loft_with_ends`] takes them: both [`LoftEnd::Free`], the railed loft as it
    /// runs; square or drafted to a planar section, conditioned on the skin through the
    /// sections and the stations, the guided edges still certified within `tolerance`.
    pub ends: [LoftEnd; 2],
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
            ends: [LoftEnd::Free; 2],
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

/// Where two rails' guided wire parameters pass each other in a span of a loft, as fractions of
/// the span, asked before its stations are made. Unless the rails themselves are at one point
/// there, the loft has no size at that height, scaled or stretched ([`solidcore::sweep::loft_rails::scale_rails_pass`]).
/// `ends[r]` is rail `r`'s parameter on the first and last sections, after pairing their
/// `curves` curves; `closed` says whether each section closes.
///
/// # Errors
/// [`Error::Refused`] for a count or parameter out of range; cancellation keeps its status.
pub fn scale_rails_pass(ends: [[f64; 2]; 2], curves: usize, closed: bool) -> Result<Vec<f64>> {
    crate::session::run("scale_rails_pass", |k| {
        k.check_cancelled("sweep::loft_rails")?;
        Ok(kernel_scale_rails_pass(ends, curves, closed).map_err(refused))
    })?
}

/// A railed loft's ends as the kernel takes them: both free as they are, else as
/// [`super::loft_with_ends`] checks them ([`Error::Argument`] for a weight, order or draft
/// refused).
fn rail_ends(ends: [LoftEnd; 2]) -> Result<[solidcore::sweep::skin_ends::SkinEnd; 2]> {
    if ends == [LoftEnd::Free; 2] {
        return Ok([solidcore::sweep::skin_ends::SkinEnd::Free; 2]);
    }
    super::square_ends(ends)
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
            ends: match rail_ends(how.ends) {
                Ok(ends) => ends,
                Err(e) => return Ok(Err(e)),
            },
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
            ends: match rail_ends(how.ends) {
                Ok(ends) => ends,
                Err(e) => return Ok(Err(e)),
            },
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

/// The plain loft an application's rails move, across sections some of whose neighbours are equal
/// and only shifted: it keeps their shape between them
/// ([`solidcore::sweep::loft_rails::HeldSections`]). `sections[s][k]` holds the control points
/// of curve `k` of section `s`, each its place and its weight.
#[derive(Clone, Debug)]
pub struct HeldSections(solidcore::sweep::loft_rails::HeldSections);

impl HeldSections {
    /// The loft through `sections` at the increasing parameters `along`; `None` where there is
    /// nothing to hold, so the application's one curve through them all stays.
    ///
    /// # Errors
    /// [`Error::Refused`] in the kernel's words for sections that do not pair.
    pub fn of(sections: &[Vec<Vec<[f64; 4]>>], along: &[f64]) -> Result<Option<Self>> {
        solidcore::sweep::loft_rails::HeldSections::of(sections, along)
            .map(|held| held.map(Self))
            .map_err(refused)
    }

    /// The control points at the loft parameter `v`.
    ///
    /// # Errors
    /// [`Error::Refused`] in the kernel's words.
    pub fn at(&self, v: f64) -> Result<Vec<Vec<[f64; 4]>>> {
        self.0.at(v).map_err(refused)
    }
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

/// Whether a two-rail loft loses a kept sizing direction over its whole height, before its
/// stations are placed. The kernel's [`solidcore::sweep::loft_rails::loft_kept_direction_lost`]
/// decides from the paired section curves and guided wire parameters (`ends[r]` on the first
/// and last sections). A true result selects the turned construction, with no kept planes.
///
/// # Errors
/// The kernel's invalid-input and cancellation errors.
pub fn loft_kept_direction_lost(
    sections: &[Vec<super::LoftCurve>],
    ends: [[f64; 2]; 2],
    closed: bool,
    planes: &[SidePlane],
) -> Result<bool> {
    use solidcore::sweep::loft_rails::side_planes::SidePlane as KernelPlane;
    let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    let planes: Vec<_> = planes
        .iter()
        .map(|p| KernelPlane {
            origin: v(p.origin),
            normal: v(p.normal),
        })
        .collect();
    crate::session::run("loft_kept_direction_lost", |k| {
        k.check_cancelled("sweep::loft_rails")?;
        Ok(solidcore::sweep::loft_rails::loft_kept_direction_lost(
            k, sections, ends, closed, &planes,
        )
        .map_err(refused))
    })?
}

/// The kernel's exact guide contact events, with the same shorter-way wire interpolation
/// as [`loft_kept_direction_lost`].
///
/// # Errors
/// The kernel's invalid-input error for a count or guided parameter outside the section.
pub fn guide_contact_stations(ends: &[[f64; 2]], curves: usize, closed: bool) -> Result<Vec<f64>> {
    solidcore::sweep::loft_rails::guide_contact_stations(ends, curves, closed).map_err(refused)
}

/// The even stations and the contact events as one rising list, and the contacts' places in it
/// ([`solidcore::sweep::loft_rails::stations_with_contacts`]).
#[must_use]
pub fn stations_with_contacts(even: &[f64], contacts: &[f64]) -> (Vec<f64>, Vec<usize>) {
    solidcore::sweep::loft_rails::stations_with_contacts(even, contacts)
}

/// Skin placed rail stations on separate contact intervals, joining their common row curves.
/// `contacts` contains interior row indices; the kernel gives each side its own tangent.
/// `how` supplies the caps, end conditions and spacing, and `leaves` supplies the ordinary
/// end derivatives where `how.ends` is free. No rail certificate is implied by this skin.
///
/// With the body, which columns of `rows` each of its record faces (in order) runs along: the
/// places in a row of the curves it was swept from, ascending, none for a cap. It is the
/// kernel's own account of the skin, so it holds on every piece, also one between two contacts
/// that reaches neither end. `None` where the kernel has no account.
///
/// # Errors
/// Invalid contact rows or curves, the kernel's skin and stitch errors, or a body that does
/// not close when capped.
pub fn skin_rail_stations(
    rows: &[Vec<super::LoftCurve>],
    contacts: &[usize],
    how: &RailLoft,
    leaves: [super::LoftLeave; 2],
) -> Result<(Body, Option<Vec<Vec<usize>>>)> {
    let ends = if how.ends == [LoftEnd::Free; 2] {
        super::leave_ends(leaves)
    } else {
        rail_ends(how.ends)?
    };
    let opts = RailLoftOptions {
        cap: how.cap,
        ends,
        homogeneous_spacing: how.homogeneous_spacing,
        ..RailLoftOptions::new(1e-4)
    };
    let made = crate::session::run(
        "skin_rail_stations",
        |k| -> solidcore::Result<Out<(Brep, Traced)>> {
            let made = solidcore::sweep::loft_rails::skin_rail_stations(k, rows, contacts, &opts);
            let made = match made {
                Ok(made) => made,
                Err(e) => return Ok(Err(refused(e))),
            };
            let skin = made.skin;
            // a cap runs along no column
            let caps = skin.start_faces.iter().chain(&skin.end_faces);
            let columns = made.columns.map(|mut faces| {
                faces.extend(caps.map(|f| (*f, Vec::new())));
                faces
            });
            let expect = if how.cap {
                Expect::SOLID
            } else {
                Expect::FACES
            };
            Ok(finish_closed(k, skin.brep, expect)?.map(|b| (b, columns)))
        },
    )?;
    let (brep, columns) = made?;
    let body = Body::new(brep);
    let Some(columns) = columns else {
        return Ok((body, None));
    };
    let (_, order) = body.to_record()?;
    let mut columns: BTreeMap<FaceId, Vec<usize>> = columns.into_iter().collect();
    let faces = order.faces.iter().map(|f| columns.remove(f)).collect();
    Ok((body, faces))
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

/// How far apart the volumes are that two placings of a span's stations sweep (`rows` and
/// `others`, each its sections and stations in order), as a share of the second
/// ([`solidcore::sweep::loft_rails::stations_apart`]); `None` where a row is not a polygon of
/// single lines.
///
/// # Errors
/// [`Error::Refused`] in the kernel's words for a curve not valid.
pub fn loft_stations_apart(
    rows: &[Vec<super::LoftCurve>],
    others: &[Vec<super::LoftCurve>],
) -> Result<Option<f64>> {
    solidcore::sweep::loft_rails::stations_apart(rows, others).map_err(refused)
}

/// The most two neighbouring stations turn about `normal` and change size by
/// ([`solidcore::sweep::loft_rails::stations_step`]): each station given by the points its two
/// rails guide, each with its rail's point. `None` where a station has no size.
#[must_use]
pub fn loft_stations_step(stations: &[[([f64; 3], [f64; 3]); 2]], normal: [f64; 3]) -> Option<f64> {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let stations: Vec<_> = stations
        .iter()
        .map(|s| s.map(|(p, q)| (v(p), v(q))))
        .collect();
    solidcore::sweep::loft_rails::stations_step(&stations, v(normal))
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
    sections.iter().map(|s| kernel_frames(s)).collect()
}

/// The frames of a cross-section as the kernel's.
fn kernel_frames(frames: &[BlendFrame]) -> Vec<SectionFrame> {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    frames
        .iter()
        .map(|f| SectionFrame {
            p: v(f.p),
            leave: v(f.leave),
            bend: v(f.bend),
            bend_change: v(f.bend_change),
        })
        .collect()
}

/// A closed cross-section of [`closed_loft`].
#[derive(Clone, Debug)]
pub enum ClosedSection<'a> {
    /// Curves end to end that close.
    Curves {
        /// The curves, in order.
        curves: Vec<Curve>,
        /// Whether each curve is the chord after the one before on one curve held by points
        /// only, so that the joint between them is no corner. Empty for none.
        chords: Vec<bool>,
    },
    /// A chain of a body's edges that closes: indices into the body's record through `order`
    /// (its record's [`crate::Order`]), or into the body's own edge list without one, each edge
    /// sharing a vertex with the next.
    Edges {
        /// The body.
        body: &'a Body,
        /// Its record's order.
        order: Option<&'a crate::Order>,
        /// The edges.
        edges: Vec<usize>,
    },
}

/// What [`closed_loft`] made.
#[derive(Debug)]
pub struct ClosedLoft {
    /// The sheet.
    pub body: Body,
    /// Whether a section has a corner, which the blend's spline along the sections rounds
    /// except where the sheet's seam is.
    pub corners: bool,
}

/// A sheet of one face through closed `sections`, in order, each at `stations` stations of even
/// arc length ([`solidcore::sweep::section_blend`]), or more where the sheet needs them to follow
/// the sections without corners at its two ends, a body's edges before drawn curves. `follow` is
/// how near it is to come to them, and how near still does where that is not reached
/// ([`followed`]). The kernel pairs the sections
/// ([`solidcore::sweep::section_blend::pair_closed_sections`]), so neither the way a section is
/// drawn round nor its start matters. The sheet's seam runs through the start of the first section
/// that is a body's edges.
///
/// An end above [`Continuity::G0`] continues the face behind a body's edges out over them
/// ([`solidcore::sweep::section_blend::chain_frames_outward`]). Curves have no face, so they are
/// left straight towards the middle of the next section. Two such edges side by side that open the
/// same way are refused, unless a section between them leads the sheet round
/// ([`solidcore::sweep::section_blend::check_way_through`]).
///
/// # Errors
/// [`Error::Argument`] for a curve list or an edge index that is not valid; the kernel's
/// refusals ([`Error::Refused`] in its words for input it refuses, else by their status).
pub fn closed_loft(
    sections: &[ClosedSection<'_>],
    orders: [Continuity; 2],
    crown: [f64; 2],
    stations: usize,
    follow: [f64; 2],
) -> Result<ClosedLoft> {
    use solidcore::sweep::section_blend::pair_closed_sections;
    let bodies: Vec<(&'static str, &Body)> = sections
        .iter()
        .filter_map(|s| match s {
            ClosedSection::Curves { .. } => None,
            ClosedSection::Edges { body, .. } => Some(("section", *body)),
        })
        .collect();
    let hold = sections
        .iter()
        .position(|s| matches!(s, ClosedSection::Edges { .. }))
        .unwrap_or(0);
    let made = crate::session::run_on("closed_loft", &bodies, |k| {
        let mut loops = Vec::new();
        for section in sections {
            let read = match section {
                ClosedSection::Curves { curves, chords } => {
                    let curves = match parse(k, curves) {
                        Ok(made) => made.curves,
                        Err(e) => return Ok(Err(e)),
                    };
                    KernelLoop::of_curves(k, curves, chords)
                }
                ClosedSection::Edges { body, order, edges } => {
                    let read = crate::session::read_locked(body, |b| {
                        chain_edges(b, *order, edges)
                            .map(|chain| KernelLoop::of_edges(k, b, &chain))
                    });
                    match read {
                        Ok(read) => read,
                        Err(e) => return Ok(Err(e)),
                    }
                }
            };
            match read {
                Ok(l) => loops.push(l),
                Err(e) => return Ok(Err(status(e))),
            }
        }
        let pairing = match pair_closed_sections(&loops, hold) {
            Ok(p) => p,
            Err(e) => return Ok(Err(status(e))),
        };
        let surface = match followed(
            k,
            sections,
            &loops,
            &pairing,
            (orders, crown),
            stations,
            follow,
        ) {
            Ok(s) => s,
            Err(e) => return Ok(Err(e)),
        };
        Ok(sheet_of(k, &surface)?.map(|b| (b, pairing.corners)))
    })?;
    made.map(|(b, corners)| ClosedLoft {
        body: Body::new(b),
        corners,
    })
}

/// The surface of [`closed_loft`] with the fewest stations, from `stations` on and each time with
/// one more between every two, at which its ends stay within `wanted` of the sections there that
/// have no corners: so near, Stitch sews the sheet all round to a body's edges, and to a flat end
/// in a drawn curve. A curve that has to be left open, as a section with corners needs, strays about
/// ten times as far beside its two ends as elsewhere. Where the most stations do not reach it, or
/// more of them make no sheet, the nearest sheet within `enough` of the bodies' edges is taken,
/// which Stitch still sews to them. Where there is none, `stations` are taken: more would cost
/// everything built on the sheet and still not sew.
fn followed(
    k: &mut solidcore::kernel::Kernel,
    sections: &[ClosedSection<'_>],
    loops: &[KernelLoop],
    pairing: &Pairing,
    ends: ([Continuity; 2], [f64; 2]),
    stations: usize,
    [wanted, enough]: [f64; 2],
) -> Result<Surface> {
    let asked = closed_surface(k, sections, loops, pairing, ends, stations)?;
    let last = sections.len().saturating_sub(1);
    let mut rims = Vec::new();
    for (at, u) in [(0, 0.0), (last, 1.0)] {
        if let (Some(section), Some(own), Some(&place)) =
            (sections.get(at), loops.get(at), pairing.places.get(at))
        {
            if !own.has_corners() {
                let edges = matches!(section, ClosedSection::Edges { .. });
                rims.push((own, place, u, edges));
            }
        }
    }
    let strays =
        |k: &solidcore::kernel::Kernel, made: &Surface, count: usize| -> Result<[f64; 2]> {
            // of the bodies' edges, and of the drawn curves
            let [mut rim, mut drawn] = [0.0_f64; 2];
            for &(own, place, u, edges) in &rims {
                let off = own.strays(k, place, count, made, u).map_err(status)?;
                if edges {
                    rim = rim.max(off);
                } else {
                    drawn = drawn.max(off);
                }
            }
            Ok([rim, drawn])
        };
    // A sheet that sews to the bodies' edges comes before one that does not, and of two that sew,
    // the one nearer to both ends.
    let rank = |[rim, drawn]: [f64; 2]| (rim > enough, rim.max(drawn));
    let first = strays(k, &asked, stations)?;
    if first[0].max(first[1]) <= wanted {
        return Ok(asked);
    }
    let mut nearest = (first, asked);
    let mut count = stations;
    while count < MAX_STATIONS {
        count = (2 * count).saturating_sub(1).clamp(count + 1, MAX_STATIONS);
        let made = closed_surface(k, sections, loops, pairing, ends, count)
            .and_then(|made| Ok((strays(k, &made, count)?, made)));
        match made {
            Ok((off, made)) if off[0].max(off[1]) <= wanted => return Ok(made),
            Ok((off, made)) => {
                if off[0] <= enough && rank(off) < rank(nearest.0) {
                    nearest = (off, made);
                }
            }
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            // the nearest so far stands
            Err(_) => break,
        }
    }
    Ok(nearest.1)
}

/// The surface of [`closed_loft`] through `stations` stations of each section.
fn closed_surface(
    k: &mut solidcore::kernel::Kernel,
    sections: &[ClosedSection<'_>],
    loops: &[KernelLoop],
    pairing: &Pairing,
    (orders, crown): ([Continuity; 2], [f64; 2]),
    stations: usize,
) -> Result<Surface> {
    use solidcore::sweep::section_blend::{
        chain_frames_outward, check_way_through, closed_section_blend_surface, frames_by_position,
        frames_towards,
    };
    let mut stops = Vec::new();
    for (l, &place) in loops.iter().zip(&pairing.places) {
        stops.push(l.stops(k, place, stations).map_err(status)?);
    }
    let last = sections.len().saturating_sub(1);
    let mut frames = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        let (end, beside) = match i {
            0 => (orders[0], 1),
            i if i == last => (orders[1], last.saturating_sub(1)),
            _ => (Continuity::G0, i),
        };
        let (Some(own), Some(next), Some(here), Some(there)) = (
            loops.get(i),
            loops.get(beside),
            stops.get(i),
            stops.get(beside),
        ) else {
            return Err(Error::Argument);
        };
        let read = match section {
            _ if end == Continuity::G0 => Ok(frames_by_position(here)),
            ClosedSection::Curves { .. } => frames_towards(own, next, here),
            ClosedSection::Edges { body, order, edges } => {
                let paired: Vec<Vec3> = there.iter().map(|s| s.p).collect();
                let mut b = body.lock();
                let chain = chain_edges(&b, *order, edges)?;
                chain_frames_outward(k, &mut b, &chain, here, &paired, true)
            }
        };
        frames.push(read.map_err(status)?);
    }
    // Only a rim says which way its sheet opens: not a curve, nor an end held by position.
    let is_rim = |s: Option<&ClosedSection<'_>>| matches!(s, Some(ClosedSection::Edges { .. }));
    if !orders.contains(&Continuity::G0) && is_rim(sections.first()) && is_rim(sections.last()) {
        if let (Some(first), Some(last)) = (frames.first(), frames.last()) {
            check_way_through(first, last).map_err(status)?;
        }
    }
    let ends = [end_order(orders[0]), end_order(orders[1])];
    // a corner is at the seam, which the open fit keeps
    let surface = if pairing.corners {
        section_blend_surface(frames, ends, crown)
    } else {
        closed_section_blend_surface(frames, ends, crown)
    };
    surface.map_err(status)
}

/// The edges a chain names, by its body's record order or the body's own list.
fn chain_edges(
    b: &Brep,
    order: Option<&crate::Order>,
    edges: &[usize],
) -> Result<Vec<solidcore::topology::EdgeId>> {
    let list = b.edge_list();
    edges
        .iter()
        .map(|&i| match order {
            Some(order) => crate::order::edge(order, i),
            None => list.get(i).copied().ok_or(Error::Argument),
        })
        .collect()
}

/// A continuity as the kernel's end order.
const fn end_order(c: Continuity) -> EndOrder {
    match c {
        Continuity::G0 => EndOrder::G0,
        Continuity::G1 => EndOrder::G1,
        Continuity::G2 => EndOrder::G2,
        Continuity::G3 => EndOrder::G3,
    }
}

/// The sheet of one face with the surface `surface`.
fn sheet_of(
    k: &mut solidcore::kernel::Kernel,
    surface: &Surface,
) -> solidcore::Result<Result<Brep>> {
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    if let Err(e) =
        solidcore::blend::fillet_executive::api::create_face_from_surface(k, &mut b, surface)
    {
        return Ok(Err(status(e)));
    }
    b.refresh_cached_topology();
    finish_closed(k, b, Expect::FACES)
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
        sheet_of(k, &surface)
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
/// face's tangent plane keeps (SolidCraft's is 0.05).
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
        let chain = match chain_edges(b, order, edges) {
            Ok(chain) => chain,
            Err(e) => return Ok(Err(e)),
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
        let chain = match chain_edges(b, order, edges) {
            Ok(chain) => chain,
            Err(e) => return Ok(Err(e)),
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
        let chain = match chain_edges(b, order, edges) {
            Ok(chain) => chain,
            Err(e) => return Ok(Err(e)),
        };
        Ok(solidcore::sweep::section_blend::face_breaks(k, b, &chain).map_err(status))
    })?
}

/// Whether a face of `sheet`, a blend's ([`loft_blend`]), runs over itself
/// ([`solidcore::query::sheet_bend::net_folds`]).
///
/// # Errors
/// The kernel's, from the faces' surfaces and their evaluation.
pub fn blend_folds(sheet: &Body) -> Result<bool> {
    let folds = |net: &_| solidcore::query::sheet_bend::net_folds(net);
    Ok(of_blend_nets("blend_folds", sheet, folds)?.contains(&true))
}

/// The least radius the faces of `sheet`, a blend's ([`loft_blend`]), bend to, read at stations
/// ([`solidcore::query::sheet_bend::net_least_radius`]); `None` where they are flat.
///
/// # Errors
/// The kernel's, from the faces' surfaces and their evaluation.
pub fn blend_least_radius(sheet: &Body) -> Result<Option<f64>> {
    let least = |net: &_| solidcore::query::sheet_bend::net_least_radius(net);
    let radii = of_blend_nets("blend_least_radius", sheet, least)?;
    Ok(radii.into_iter().flatten().reduce(f64::min))
}

/// What `read` gives for the net of each face of `sheet` that has one.
fn of_blend_nets<T>(
    op: &'static str,
    sheet: &Body,
    read: impl Fn(&solidcore::nurbs::b_spline_surface::BSplineSurface) -> solidcore::error::Result<T>,
) -> Result<Vec<T>> {
    use solidcore::blend::fillet_section::station::as_b_spline;
    let found = crate::session::read_body(op, sheet, |k, b| {
        let mut found = Vec::new();
        for &f in b.face_list() {
            let Some(surface) = solidcore::topology::face::p2::surface(b, f)? else {
                continue;
            };
            if let Some(net) = as_b_spline(k, surface)? {
                found.push(read(&net)?);
            }
        }
        Ok(Some(found))
    })?;
    Ok(found.unwrap_or_default())
}

/// The share of the direction `leave` that the support face keeps at the middle one of `frames`,
/// read through that face along `leave` ([`solidcore::sweep::section_blend::share_in_face`]).
#[must_use]
pub fn share_in_face(frames: &[BlendFrame], leave: [f64; 3]) -> f64 {
    let frames = kernel_frames(frames);
    solidcore::sweep::section_blend::share_in_face(&frames, Vec3::new(leave[0], leave[1], leave[2]))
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
