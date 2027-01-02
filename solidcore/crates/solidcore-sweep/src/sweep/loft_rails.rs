//! A loft guided by one or two rails: stations between its sections, each the plain loft there
//! moved so the points the rails guide land on them, skinned, with every guided edge certified
//! within the caller's tolerance of its rail.
//!
//! Upstream: none (not in SMLib). The station maps are SolidCraft's (`crates/kernel/src/
//! loft_rails.rs` at 52afe21: `railed`, `station_map`, `rail`, `centroid`), moved into the
//! kernel so no application builds them; the certificate and the placement of the stations are
//! new (tangency-labs/solidcore#3140, its hull case).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`loft_rails`]       | (none; SolidCraft's `railed`, then the loft) |
//! | [`sweep_two_rails`]  | (none; the two-rail sweep, The NURBS Book §10.4) |
//! | [`RailSection`]      | (none; SolidCraft's `Section`) |
//! | [`RailLoftOptions`]  | (none) |
//! | `station_map` (private) | (none; SolidCraft's `station_map`) |
//! | [`side_planes()`]    | (none) |
//! | [`move_rail_station`] | (none; SolidCraft's `station_map` applied) |
//! | [`span_normal`], [`folds_back`], [`Fold`] | (none) |
//! | [`stations_apart`], [`stations_step`] | (none) |
//! | `warp` (private)     | (none; SolidCraft's `warp_station`/`refine`, PR #12188) |
//! | [`certificate`]      | (none) |
//!
//! **The stations (SolidCraft's construction, carried over).** The sections are at loft
//! parameters in proportion to the mean distance between their curves' starts. The plain loft
//! at a parameter `v` moves each control point of each section curve along the curve through
//! its counterparts in every section (a line between two sections; the kernel's interpolation
//! of degree `min(3, sections - 1)` at the sections' parameters across more). Counterpart curves
//! of different weights are first put over one denominator, the product of theirs
//! (`common_denominators`). Where that would pass the kernel's largest degree each keeps its own,
//! brought close to 1 (`own_denominators`), and the weights go across as the control points do.
//! Where some neighbouring sections are equal and only shifted, each control point goes from
//! section to section on its own cubic instead, so the loft keeps their shape between them
//! ([`HeldSections`]). A rail meets each
//! section where it crosses the section's plane, at a point of the section's curves within the
//! loft's tolerance ([`RailLoftOptions::tolerance`]); that point, as a wire parameter
//! (the curve's index plus the fraction of its parameter range), is the point the rail guides.
//! A station at `v`, `f` of the way across its span, takes the plain loft there, the guided
//! point at the wire parameter `f` of the way between the span's two, and the rail's crossing
//! of the plane through that point square to the section planes' normals turned `f` of the
//! way, nudged so that at each section it is the section's own point. The station's map
//! ([`station_map`]) puts the guided points on those points: with one rail it turns about the
//! loft's direction and sizes about the station's middle (its curves' centroid by length),
//! shifted along the loft as far as the rail leads or lags; with two it moves with the first,
//! turns and sizes with the line between them, and leans to follow the second. Its size and
//! its lean are taken over the chord's own measure of its part across the loft's direction, so
//! the guided points land within the rounding of the move (`turn_map`). One rail that guides
//! every section at its middle has nothing to turn or size about, so each station only moves
//! with it. The loft's
//! direction at a station is the central difference of the plain loft's middles over `1e-4`
//! of the loft parameter, SolidCraft's convention. A side of the loft whose edge lies in one
//! plane in every section, a plane one of its one or two rails lies in, keeps it: the station is
//! sized along and across the plane instead of turned ([`mod@side_planes`]), so a half
//! body's face on its symmetry plane stays flat there. Which move a station gets is decided
//! from the geometry before either is built: it is sized that way only where the geometry
//! certifies that the move lands its guided points and keeps every kept plane, and it is turned
//! as before elsewhere (a rail crossing a plane, a way the chord does not run, two almost
//! parallel kept planes the rails size apart, a move whose rounding would pass the tolerance;
//! [`mod@side_planes`], "What a kept move guarantees" and "When the station turns instead").
//! A two-section homothetic polygon loft whose guided chord loses a kept sizing direction
//! turns throughout its height. For that construction, each guide's exact change of contact
//! from one polygon edge to the next is a station, including at the wire seam. The skin is
//! built and certified separately between these stations, with independent one-sided
//! tangents, and joined on the common station curves. Midpoint refinement alone cannot
//! represent those corners. Other constructions keep their existing stations and skin.
//! With three or more rails ([`MAX_RAILS`] at
//! most) each station is warped instead ([`warp`]): the curves are refined to
//! [`warp::WARP_SPANS`] spans or one per rail, whichever is more, one affine move fits the guided points, and an
//! inverse-multiquadric field takes up the rest, solved through the curves.
//!
//! **Where the stations go, and the certificate.** Each span between two sections starts with
//! one station at its middle. The stations and sections are skinned
//! ([`crate::sweep::api_surfaces::create_skin_primitive`]), and for each rail, between each two
//! neighbouring stations, the distance between the skin and the rail is bounded
//! ([`certificate::span_bound`]): every point of the rail's arc there is proved within the
//! bound of the skin, and a curve of the skin within it of the rail. A span whose bound is above
//! the tolerance gets a station at its middle, and the loft is skinned and bounded again. This
//! terminates by construction: each round adds a station, and past the caller's
//! [`RailLoftOptions::max_wires`] the loft is refused, naming the bound reached, the tolerance
//! asked and the stations used ([`crate::error::sweep::SweepFailure::RailPastStationCap`]). No
//! tolerance is loosened and no uncertified loft is returned. A span's rail ends are found on
//! the skin's surfaces by projection (not trusted: the bound holds for any correspondence), and
//! the span is bounded on the surface both lie nearest at once (a rail along an edge between two
//! faces lies on both).
//!
//! **Refused**, naming why: no section or one, no rail or more than sixteen; sections whose curves
//! do not pair (counts, or degrees or knots once made compatible, differing by more than `1e-9`
//! relative, SolidCraft's convention), or whose own weights would fall to 0 on the way from one
//! section to the next; two sections on top of each other; a rail not crossing a section's
//! plane exactly once, or crossing it farther than the loft's tolerance from its curves; two
//! rails at one point of a section; a rail through the stations' middle without guiding every
//! section at its middle, or two rails meeting
//! (the station shrinks to nothing, within `1e-6` of the loft's size, SolidCraft's convention);
//! a tolerance not finite and positive.
//! Two rails whose guided points pass each other round a section while the rails themselves are
//! apart are refused before stations are made, with either fit: both divide the rails' chord by
//! the guided points' vanishing one, whether or not a station happened to stand there
//! ([`scale_rails_pass`]). With [`RailFit::Stretch`] a station's area is the plain one's times
//! that quotient: without bound on both sides of the height, and turned half round from one to
//! the other. Rails that cross at that height, at one point within the loft's tolerance, keep
//! the quotient finite on both sides of it, and are lofted.
//!
//! **One profile along two rails ([`sweep_two_rails`]).** The two-rail sweep (Piegl and
//! Tiller, *The NURBS Book*, 2nd ed., §10.4: a sweep as a skin through placed sections): an open
//! profile whose ends lie on an end of each rail (within the body tolerance; a rail drawn
//! towards the profile is run from its end) is placed at
//! stations of the rails' common parameter (each rail's natural range mapped linearly onto
//! `[0, 1]`): at `f` the rails' points `A`, `B`, the chord `c = B - A`, its unit `ĉ` and size
//! `k = |c| / |c0|`, and the direction of travel `d`, the mean of the rails' unit tangents made
//! square to the chord. Each control point `x` of the profile goes to `A + M (x - A0)`, `M` the
//! frame turning `d0` onto `d` unsized and `ĉ0` onto `ĉ` sized by `k`, the third way `d × ĉ`
//! sized by `k` ([`RailFit::Scale`]) or kept ([`RailFit::Stretch`]). The chord lands on the
//! chord, so the profile's ends lie on the rails at every station; at `f = 0` the map is the
//! identity, so the profile is swept as drawn. The stations are placed and certified by the
//! same loop as the loft's (`skin_and_certify`), each rail bounded against the skin's guided
//! edge. Refused, naming why: a closed profile or one asked to close or cap (two-rail sweeps
//! take open profiles), profile curves not end to end, the profile's ends not on the rails'
//! ends, rails leaving the profile the opposite ways, rails meeting (the chord within `1e-6` of the
//! size), the mean tangent along the chord.
//!
//! Deviations: SolidCraft crosses a rail's polyline from the previous crossing on; here a rail
//! is a kernel curve crossed exactly ([`crate::sweep::stations`]), so a rail crossing a station's
//! or section's plane more than once is refused instead of taking the next crossing. SolidCraft
//! places a fixed count of stations evenly and does not bound the skin between them; here they
//! are placed where the certificate asks. SolidCraft's station map divides its size and its lean
//! by the length of the chord's part across the loft's direction; here they are divided by the
//! chord's own measure of that part (`turn_map`), which the map multiplies them by, so rails
//! almost in line along the loft land on both. No recursion: the refinement is a loop.

pub mod centerline;
mod fold;
mod held;
pub mod side_planes;
mod turned;
mod warp;

pub use fold::{folds_back, span_normal, Fold};
pub use held::{HeldSections, SectionPoints};
use side_planes::{directions, kept_map, side_planes, SidePlane};
pub use turned::{stations_apart, stations_step, GuidedPair};
use warp::{refine_column, warp_station, WARP_SPANS};

use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::geom_utility::p2::segment_segment_closest_point;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::certificate;
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::crv_fit::p1::{interp_given_params, interp_knot_vector};
use crate::nurbs::knots::{KnotVector, Side, MAX_DEGREE};
use crate::nurbs::math::{CPoint, NOW};
use crate::query::distance_bound::BezierPatches;
use crate::sweep::api_surfaces::{
    create_skin_primitive_with_ends, create_skin_primitive_with_sources_and_ends, SkinPrimitive,
    SkinSources,
};
use crate::sweep::loft_sections::runs::SectionCurve;
use crate::sweep::skin_ends::{SkinEnd, SkinStarts};
use crate::sweep::stations::{
    apply, rail_crossing_in, rail_crossings_all, rail_frame, Map, RailFit,
};
use crate::topology::FaceId;

const OP: &str = "sweep::loft_rails";

/// The default most wires (sections and stations together) one loft is skinned through: a
/// resource bound, not derived.
pub const DEFAULT_MAX_WIRES: usize = 257;
/// Most sections.
pub const MAX_SECTIONS: usize = 100;
/// Most curves in a section.
pub const MAX_CURVES: usize = 1000;
/// Most guide rails.
pub const MAX_RAILS: usize = 16;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// A section of a railed loft: its plane and its curves in order.
#[derive(Debug, Clone)]
pub struct RailSection<'a> {
    /// A point of its plane.
    pub origin: Point3,
    /// Its plane's normal.
    pub normal: Vec3,
    /// Its curves, in order (each a B-spline; counterparts in every section pair).
    pub curves: Vec<&'a Curve>,
}

/// A section of a railed loft: either on a plane (`Some((origin, normal))`) or a 3D curve chain
/// in space (`None`).
#[derive(Debug, Clone)]
pub struct SpaceRailSection<'a> {
    /// A point of its plane and the plane's normal, or `None` when the section is a 3D curve
    /// chain in space.
    pub plane: Option<(Point3, Vec3)>,
    /// Its curves, in order (each a B-spline; counterparts in every section pair).
    pub curves: Vec<&'a Curve>,
}

/// The floor of a [`Tolerance::Relative`] certificate, mm: a loft's size never makes it finer.
pub const RELATIVE_TOLERANCE_FLOOR: f64 = 1e-6;

/// The most a guided edge may stray from its rail.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tolerance {
    /// A length, mm.
    Absolute(f64),
    /// A fraction of the loft's own size (the diagonal of its sections' control points),
    /// at least [`RELATIVE_TOLERANCE_FLOOR`].
    Relative(f64),
}

impl Tolerance {
    /// Whether the number it holds is finite and positive.
    #[must_use]
    pub fn is_valid(self) -> bool {
        match self {
            Self::Absolute(t) | Self::Relative(t) => t.is_finite() && t > 0.0,
        }
    }

    /// The tolerance in mm for a loft of `size`.
    #[must_use]
    pub fn resolve(self, size: f64) -> f64 {
        match self {
            Self::Absolute(t) => t,
            Self::Relative(r) => (r * size).max(RELATIVE_TOLERANCE_FLOOR),
        }
    }
}

/// How a railed loft is built.
#[allow(clippy::struct_excessive_bools)] // independent settings, not exclusive states
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailLoftOptions {
    /// How the rails size a station.
    pub fit: RailFit,
    /// Whether the sections' curves close.
    pub closed: bool,
    /// The skin's degree across the wires, 1 to 3.
    pub degree: usize,
    /// Whether the loft is capped at its ends.
    pub cap: bool,
    /// The most a guided edge may stray from its rail: the certificate's tolerance, the
    /// caller's (finite and positive).
    pub tolerance: Tolerance,
    /// The most wires, sections and stations together, the loft is skinned through: a
    /// resource bound ([`DEFAULT_MAX_WIRES`]).
    pub max_wires: usize,
    /// How the skin leaves its first section and arrives at its last
    /// ([`crate::sweep::skin_ends`]): free, the skin through the wires as it runs; square (or
    /// drafted) to a planar section, conditioned on the skin through the sections and the
    /// stations, so the guided edges are certified against the rails with the ends' bend in
    /// the first and last spans.
    pub ends: [SkinEnd; 2],
    /// Whether stations warped along three or more rails lean where their guided points lie
    /// across the loft's direction, as they did before that was mended (the walls beside such a
    /// section then tilt off it): for a caller that keeps the shape of a loft it made
    /// then. Off, every station's guided points land on the rails.
    pub leaning_warp: bool,
    /// Whether the wires are spaced as before #33625 ([`SkinStarts::homogeneous_spacing`]): for
    /// a caller that keeps the shape of a loft it made then. The plain loft is then also the one
    /// curve through all the sections it was made with, equal neighbours or not
    /// ([`HeldSections`]).
    pub homogeneous_spacing: bool,
}

impl RailLoftOptions {
    /// A loft certified to `tolerance`, scaled by its rails, open, uncapped, skinned cubic,
    /// through at most [`DEFAULT_MAX_WIRES`] wires.
    #[must_use]
    pub const fn new(tolerance: f64) -> Self {
        Self {
            fit: RailFit::Scale,
            closed: false,
            degree: 3,
            cap: false,
            tolerance: Tolerance::Absolute(tolerance),
            max_wires: DEFAULT_MAX_WIRES,
            ends: [SkinEnd::Free; 2],
            leaning_warp: false,
            homogeneous_spacing: false,
        }
    }

    /// As [`RailLoftOptions::new`], certified to `fraction` of the loft's size.
    #[must_use]
    pub const fn relative(fraction: f64) -> Self {
        Self {
            tolerance: Tolerance::Relative(fraction),
            ..Self::new(0.0)
        }
    }
}

/// A railed loft: its skin, the wires it was skinned through, and per rail the bound proved
/// on its guided edge (each at most the tolerance).
#[derive(Debug)]
pub struct RailedLoft {
    /// The skin.
    pub skin: SkinPrimitive,
    /// The wires skinned, sections and stations together.
    pub wires: usize,
    /// Per rail, the largest bound proved between it and the skin.
    pub bounds: Vec<f64>,
}

/// Each side face of a skin with the columns it runs along: the places in a row of the curves it
/// was swept from, ascending, each once. `None` where the skin does not say
/// ([`SkinSources::NotTraced`]).
pub type SideColumns = Option<Vec<(FaceId, Vec<usize>)>>;

/// The skin through placed rail stations ([`skin_rail_stations`]).
#[derive(Debug)]
pub struct StationSkin {
    /// The skin.
    pub skin: SkinPrimitive,
    /// The columns of the rows its side faces run along.
    pub columns: SideColumns,
}

/// A section curve as plain numbers: degree, full knots, Euclidean control points, weights
/// (`None` for a polynomial curve).
#[derive(Debug, Clone)]
pub(crate) struct Plain {
    degree: usize,
    knots: Vec<f64>,
    points: Vec<Point3>,
    weights: Option<Vec<f64>>,
}

impl Plain {
    fn of(c: &Curve) -> Result<Self> {
        // a line keeps its B-spline part's NURB unmade until asked: made on a copy here
        let base = match c.kind() {
            crate::curve::curve::CurveKind::Line(l) => l.base_with_nurb()?,
            _ => std::borrow::Cow::Borrowed(
                c.b_spline_base()
                    .ok_or_else(|| unsupported("a section curve with no NURBS form"))?,
            ),
        };
        let degree = base.degree()?;
        let (unique, mult) = base.knots(None)?;
        let mut knots = Vec::new();
        for (&x, &n) in unique.iter().zip(&mult) {
            knots.extend(std::iter::repeat_n(x, n));
        }
        let (points, weights) = base.control_polygon()?;
        if !weights.is_empty() && weights.len() != points.len() {
            return Err(invalid("a curve's weights do not match its control points"));
        }
        Ok(Self {
            degree,
            knots,
            points,
            weights: (!weights.is_empty()).then_some(weights),
        })
    }

    /// The same curve with control points `points`.
    fn with(&self, points: Vec<Point3>) -> Self {
        Self {
            points,
            ..self.clone()
        }
    }

    /// The weight of its control point `i`, 1 on a polynomial curve.
    fn weight(&self, i: usize) -> f64 {
        let weight = self.weights.as_ref().and_then(|w| w.get(i)).copied();
        weight.unwrap_or(1.0)
    }

    /// Its control points, each with its weight.
    fn weighted_points(&self) -> Vec<[f64; 4]> {
        self.points
            .iter()
            .enumerate()
            .map(|(i, p)| [p.x, p.y, p.z, self.weight(i)])
            .collect()
    }

    /// Whether its weights are not all one.
    fn is_rational(&self) -> bool {
        self.weights
            .as_ref()
            .is_some_and(|w| w.iter().any(|x| (x - 1.0).abs() > 1e-12))
    }

    /// Whether `other` pairs with it (SolidCraft's `pairs`): the same degree, counts, and
    /// knots and weights within `1e-9` relative.
    fn pairs(&self, other: &Self) -> bool {
        self.same_basis(other) && self.same_weights(other)
    }

    /// Whether `other` has the same degree, counts, and knots within `1e-9` relative.
    fn same_basis(&self, other: &Self) -> bool {
        self.degree == other.degree
            && self.points.len() == other.points.len()
            && self.knots.len() == other.knots.len()
            && self
                .knots
                .iter()
                .zip(&other.knots)
                .all(|(x, y)| near(*x, *y))
    }

    /// Whether `other` has the same weights within `1e-9` relative.
    fn same_weights(&self, other: &Self) -> bool {
        match (&self.weights, &other.weights) {
            (None, None) => true,
            (Some(a), Some(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| near(*x, *y)),
            (Some(w), None) | (None, Some(w)) => w.iter().all(|x| near(*x, 1.0)),
        }
    }

    fn nurb(&self) -> Result<NurbCurve> {
        let mut pw = Vec::with_capacity(self.points.len());
        for (i, q) in self.points.iter().enumerate() {
            match &self.weights {
                None => pw.push(CPoint::new(q.x, q.y, q.z, NOW)),
                Some(w) => {
                    let w = *w
                        .get(i)
                        .ok_or_else(|| invalid("a weight per control point"))?;
                    pw.push(CPoint::new(q.x * w, q.y * w, q.z * w, w));
                }
            }
        }
        NurbCurve::new(pw, self.degree, self.knots.clone())
    }

    fn curve(&self) -> Result<Curve> {
        let (unique, mult) = unique(&self.knots);
        let b = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: self.degree,
            control_points: &self.points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &mult,
            knots: &unique,
            knot_type: KnotType::Unspecified,
            weights: self.weights.as_deref(),
            trim: None,
        })?;
        Ok(Curve::from(b))
    }

    /// Its point `f` (0 to 1) of the way along its parameter range.
    fn point_at(&self, nurb: &NurbCurve, f: f64) -> Result<Point3> {
        let (Some(&t0), Some(&t1)) = (
            self.knots.get(self.degree),
            self.knots.get(self.points.len()),
        ) else {
            return Err(invalid("a curve's knots"));
        };
        nurb.eval(t0 + (t1 - t0) * f.clamp(0.0, 1.0), Side::Left)
    }
}

/// Whether two knots or weights are the same within `1e-9` relative (SolidCraft's convention).
fn near(x: f64, y: f64) -> bool {
    (x - y).abs() <= 1e-9 * (1.0 + x.abs())
}

/// Whether `points` are collinear, to `1e-9` of their extent (a point not finite is not).
fn collinear(points: &[Point3]) -> bool {
    let Some(&a) = points.first() else {
        return true;
    };
    if !points
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
    {
        return false;
    }
    let (mut lo, mut hi) = (a, a);
    for p in points {
        lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let extent = lo.distance(hi);
    if extent == 0.0 {
        return true;
    }
    // the far end from `a` fixes the direction; every point's distance from that line
    let far = points
        .iter()
        .copied()
        .max_by(|p, q| a.distance(*p).total_cmp(&a.distance(*q)))
        .unwrap_or(a);
    let d = far - a;
    let Ok(u) = d.unitize() else {
        return true;
    };
    points.iter().all(|p| {
        let v = *p - a;
        (v - u * v.dot(u)).length() <= 1e-9 * extent
    })
}

/// Gives each straight curve (collinear control points, unit weights) the weights of its
/// column's rational curve: the same line, only its parametrization changes. Solidcore pairs
/// curves by their weights; any other curve is left as it is, for [`common_denominators`].
fn take_partner_weights(sections: &mut [Vec<(Plain, NurbCurve)>]) -> Result<()> {
    let n = sections.first().map_or(0, Vec::len);
    for k in 0..n {
        let partner = sections
            .iter()
            .filter_map(|s| s.get(k))
            .map(|(p, _)| p)
            .find(|p| p.is_rational())
            .and_then(|p| p.weights.clone());
        let Some(w) = partner else {
            continue;
        };
        for s in sections.iter_mut() {
            let Some((plain, nurb)) = s.get_mut(k) else {
                continue;
            };
            if !plain.is_rational() && plain.points.len() == w.len() && collinear(&plain.points) {
                plain.weights = Some(w.clone());
                *nurb = plain.nurb()?;
            }
        }
    }
    Ok(())
}

/// The homogeneous weight of a control point, 1 on a polynomial curve.
fn weight_of(curve: &NurbCurve, p: &CPoint) -> f64 {
    if curve.is_rational() {
        p.w
    } else {
        1.0
    }
}

/// Whether two curves on one knot vector have one denominator: their weights are the same but for
/// rounding. Not as loosely as [`Plain::pairs`] tells, since the other denominators multiply what
/// differs.
fn one_denominator(a: &NurbCurve, b: &NurbCurve) -> bool {
    a.cpts().iter().zip(b.cpts()).all(|(x, y)| {
        let (x, y) = (weight_of(a, x), weight_of(b, y));
        (x - y).abs() <= 1e-14 * (1.0 + x.abs())
    })
}

/// Per curve, the one that stands for its denominator: the first with it, itself if none.
fn denominators(curves: &[NurbCurve]) -> Vec<usize> {
    let mut stands_for: Vec<usize> = Vec::new();
    for (i, c) in curves.iter().enumerate() {
        let known = stands_for
            .iter()
            .enumerate()
            .filter(|(j, at)| j == *at)
            .map(|(j, _)| j)
            .find(|j| curves.get(*j).is_some_and(|d| one_denominator(d, c)));
        stands_for.push(known.unwrap_or(i));
    }
    stands_for
}

/// Put compatible splines over the product of their denominators, a polynomial's being 1.
/// Curves with one denominator (`stands_for`) count it once, so the degree grows with the
/// denominators there are and not with the sections.
fn common_denominators(curves: &mut [NurbCurve], stands_for: &[usize]) -> Result<()> {
    multiply_spans(curves, |pieces, own, span| {
        let mut others = Vec::new();
        for (other, column) in pieces.iter().enumerate() {
            if stands_for.get(other) != Some(&other) || stands_for.get(own) == Some(&other) {
                continue;
            }
            let factor = column
                .get(span)
                .ok_or_else(|| invalid("compatible section spans"))?;
            others.push(factor.cpts().iter().map(|p| weight_of(factor, p)).collect());
        }
        Ok(others)
    })
}

/// Bring the weights of each compatible spline close to 1, each curve still over a denominator
/// of its own, where the product of them all would be of too high a degree. On each Bezier span
/// the factor is the cubic with the value and the slope of one over the weight at both ends, so
/// the weight is 1 there and has no slope. Blended point by point with the others, a curve that
/// is smooth where its spans meet then stays smooth there. The skin runs through the control
/// points times their weights. So where two curves of a section meet, their walls share an edge
/// between the stations too only if each curve's weight there is the same in every section, as
/// it is here and over a common denominator. (Beside an end the weight rises steeply from, the
/// cubic falls by at most three quarters, so it stays positive; the weight then keeps some of
/// its slope there.) The degree grows by three, whatever the number of denominators.
fn own_denominators(curves: &mut [NurbCurve]) -> Result<()> {
    multiply_spans(curves, |pieces, own, span| {
        let piece = pieces
            .get(own)
            .and_then(|spans| spans.get(span))
            .ok_or_else(|| invalid("compatible section spans"))?;
        let weights: Vec<f64> = piece.cpts().iter().map(|p| weight_of(piece, p)).collect();
        let ([first, second, ..], [.., before, last]) = (weights.as_slice(), weights.as_slice())
        else {
            return Err(invalid("compatible section spans"));
        };
        #[allow(clippy::cast_precision_loss)] // at most the kernel's largest degree
        let degree = piece.degree() as f64;
        // the cubic's coefficient beside an end, from the weight there and the one beside it
        let beside = |end: f64, next: f64| {
            let falls = degree * (next / end - 1.0) / 3.0;
            (1.0 - falls.min(0.75)) / end
        };
        Ok(vec![vec![
            1.0 / first,
            beside(*first, *second),
            beside(*last, *before),
            1.0 / last,
        ]])
    })
}

/// Multiply compatible splines by polynomials, span by Bezier span: `factors` gives the
/// Bernstein coefficients of each one for a curve on a span, from all the curves' pieces
/// (`pieces[curve][span]`). Multiplying all four homogeneous coordinates leaves each curve and
/// its parameter unchanged. Bernstein products are exact to rounding.
fn multiply_spans(
    curves: &mut [NurbCurve],
    factors: impl Fn(&[Vec<NurbCurve>], usize, usize) -> Result<Vec<Vec<f64>>>,
) -> Result<()> {
    use crate::nurbs::bezier::{func_multiply_crv_4d, product_matrix};
    let pieces = curves
        .iter()
        .map(NurbCurve::decompose_bez)
        .collect::<Result<Vec<_>>>()?;
    let spans = pieces.first().map_or(0, Vec::len);
    let mut outputs = Vec::new();
    for (own, source) in pieces.iter().enumerate() {
        let mut points = Vec::new();
        let mut knots = Vec::new();
        let mut degree = 0;
        for span in 0..spans {
            let piece = source
                .get(span)
                .ok_or_else(|| invalid("compatible section spans"))?;
            let mut cp = piece.cpts().to_vec();
            if !piece.is_rational() {
                for p in &mut cp {
                    p.w = 1.0;
                }
            }
            degree = piece.degree();
            for factor in factors(&pieces, own, span)? {
                let by = factor.len().saturating_sub(1);
                let next = degree
                    .checked_add(by)
                    .ok_or_else(|| invalid("section degree"))?;
                let pm = product_matrix(by, degree)?;
                let mut out = vec![CPoint::new(0.0, 0.0, 0.0, 0.0); next + 1];
                func_multiply_crv_4d(&factor, by, &cp, degree, &pm, 0, next, &mut out)?;
                cp = out;
                degree = next;
            }
            let lo = *piece
                .knots()
                .first()
                .ok_or_else(|| invalid("section knots"))?;
            if span == 0 {
                knots.extend(std::iter::repeat_n(lo, degree + 1));
                points.extend(cp);
            } else {
                knots.extend(std::iter::repeat_n(lo, degree));
                points.extend(cp.into_iter().skip(1));
            }
        }
        let hi = source
            .last()
            .and_then(|p| p.knots().last())
            .copied()
            .ok_or_else(|| invalid("section knots"))?;
        knots.extend(std::iter::repeat_n(hi, degree + 1));
        outputs.push(NurbCurve::new(points, degree, knots)?);
    }
    for (curve, out) in curves.iter_mut().zip(outputs) {
        *curve = out;
    }
    Ok(())
}

/// The sections' curves (`given`: each section's, in order) as plain curves, a straight curve
/// given its partner's weights ([`take_partner_weights`]). Refused as `unpaired` unless every
/// section's k-th curve has the degree and the knots of the others' ([`Plain::same_basis`]). Its
/// weights are theirs too, or its own where there are too many for one ([`own_denominators`]).
fn pair_section_column(sections: &mut [Vec<(Plain, NurbCurve)>], column: usize) -> Result<()> {
    let plains: Vec<_> = sections.iter().filter_map(|s| s.get(column)).collect();
    if plains
        .first()
        .is_some_and(|first| plains.iter().all(|p| first.0.pairs(&p.0)))
    {
        return Ok(());
    }
    let mut curves: Vec<_> = plains.iter().map(|(_, n)| n.clone()).collect();
    crate::nurbs::crv_tool::p2::make_compatible_exact(&mut curves)?;
    // A polynomial curve has the denominator 1. It is multiplied by its partners' as they are
    // by its, so it stays the curve it was; an arc's weights are never assigned to it.
    if curves
        .windows(2)
        .any(|pair| matches!(pair, [a, b] if !one_denominator(a, b)))
    {
        let stands_for = denominators(&curves);
        let distinct = stands_for
            .iter()
            .enumerate()
            .filter(|(i, at)| i == *at)
            .count();
        let degree = curves.first().map_or(0, NurbCurve::degree);
        // the degree over the product of the denominators
        if degree.saturating_mul(distinct) <= MAX_DEGREE {
            common_denominators(&mut curves, &stands_for)?;
        } else {
            own_denominators(&mut curves)?;
        }
    }
    for (section, curve) in sections.iter_mut().zip(curves) {
        let rational = curve.is_rational();
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for cp in curve.cpts() {
            let w = if rational { cp.w } else { 1.0 };
            if !w.is_finite() || w <= 0.0 {
                return Err(invalid("a section's rational weight must be positive"));
            }
            points.push(Point3::new(cp.x / w, cp.y / w, cp.z / w));
            weights.push(w);
        }
        let plain = Plain {
            degree: curve.degree(),
            knots: curve.knots().to_vec(),
            points,
            weights: rational.then_some(weights),
        };
        let entry = section
            .get_mut(column)
            .ok_or_else(|| invalid("a section's curves"))?;
        *entry = (plain, curve);
    }
    Ok(())
}

fn check_section_curves(curves: &[&Curve]) -> Result<()> {
    if curves.is_empty() || curves.len() > MAX_CURVES {
        return Err(invalid("a section has 1 to 1000 curves"));
    }
    Ok(())
}

fn paired_sections(
    given: &[&[&Curve]],
    unpaired: &'static str,
    admission: Result<()>,
) -> Result<Vec<Vec<(Plain, NurbCurve)>>> {
    let mut sections = Vec::new();
    for s in given {
        check_section_curves(s)?;
        let mut curves = Vec::new();
        for c in *s {
            let plain = Plain::of(c)?;
            let nurb = plain.nurb()?;
            curves.push((plain, nurb));
        }
        sections.push(curves);
    }
    take_partner_weights(&mut sections)?;
    // Convert each corresponding piece to a common exact spline basis before pairing.
    // Keep already paired columns unchanged, including their parameter domains.
    let columns = sections.first().map_or(0, Vec::len);
    admission?;
    if sections.iter().all(|s| s.len() == columns) {
        for column in 0..columns {
            pair_section_column(&mut sections, column)?;
        }
    }
    take_partner_weights(&mut sections)?;
    let lead = sections.first().ok_or_else(|| invalid("sections"))?;
    let n = lead.len();
    if sections
        .iter()
        .any(|s| s.len() != n || s.iter().zip(lead).any(|(a, b)| !a.0.same_basis(&b.0)))
    {
        return Err(unsupported(unpaired));
    }
    Ok(sections)
}

/// The loft's size: the diagonal of the box of the sections' control points, each finite.
fn size_of(sections: &[Vec<(Plain, NurbCurve)>]) -> Result<f64> {
    let mut lo = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (plain, _) in sections.iter().flatten() {
        for p in &plain.points {
            if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                return Err(invalid("a section's control point is not finite"));
            }
            lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
    }
    Ok(lo.distance(hi))
}

/// One of a section's curves across more than two sections ([`across_curves`]).
struct Across {
    /// Per control point, the curve through its counterparts in every section.
    points: Vec<NurbCurve>,
    /// Per control point, the curve through their weights (its x), where the sections' curves
    /// have weights of their own ([`own_denominators`]); else none.
    weights: Vec<NurbCurve>,
}

/// The plain loft across more than two sections at the parameters `along`: per (curve, control
/// point), the curve through its counterparts in every section (the kernel's interpolation of
/// degree `min(3, sections - 1)`), and through their weights where those differ. None for two
/// sections: [`blend`] goes straight between them.
fn across_curves(sections: &[Vec<(Plain, NurbCurve)>], along: &[f64]) -> Result<Vec<Across>> {
    let count = sections.len();
    let mut across = Vec::new();
    if count <= 2 {
        return Ok(across);
    }
    let lead = sections.first().ok_or_else(|| invalid("sections"))?;
    let degree = (count - 1).min(3);
    let knots = interp_knot_vector(along, degree)?;
    let kv = KnotVector::from_slice(&knots)?;
    for (kk, (plain, _)) in lead.iter().enumerate() {
        let mut column = sections.iter().filter_map(|s| s.get(kk));
        let own_weights = column.any(|(c, _)| !c.same_weights(plain));
        let mut per = Across {
            points: Vec::new(),
            weights: Vec::new(),
        };
        for j in 0..plain.points.len() {
            let mut pts = Vec::new();
            let mut weights = Vec::new();
            for s in sections {
                let (q, w) = s
                    .get(kk)
                    .and_then(|(c, _)| c.points.get(j).map(|q| (*q, c.weight(j))))
                    .ok_or_else(|| invalid("a section's control point"))?;
                pts.push(q);
                weights.push(Vec3::X * w);
            }
            per.points
                .push(interp_given_params(&pts, along, &kv, degree)?);
            if own_weights {
                per.weights
                    .push(interp_given_params(&weights, along, &kv, degree)?);
            }
        }
        across.push(per);
    }
    Ok(across)
}

/// The plain loft's curves at the parameter `v`: each control point `v` of the way between
/// two sections, or on its curve across more ([`across_curves`]), and so its weight where the
/// sections' curves have weights of their own.
fn blend(
    sections: &[Vec<(Plain, NurbCurve)>],
    across: &[Across],
    v: f64,
) -> Result<Vec<(Plain, NurbCurve)>> {
    let lead = sections.first().ok_or_else(|| invalid("sections"))?;
    let mut out = Vec::new();
    if sections.len() == 2 {
        let last = sections.last().ok_or_else(|| invalid("sections"))?;
        for ((a, _), (b, _)) in lead.iter().zip(last) {
            let pts = a
                .points
                .iter()
                .zip(&b.points)
                .map(|(p, q)| *p + (*q - *p) * v)
                .collect();
            let mut plain = a.with(pts);
            if !b.same_weights(a) {
                let between = |i| a.weight(i) + (b.weight(i) - a.weight(i)) * v;
                plain.weights = Some((0..a.points.len()).map(between).collect());
            }
            let nurb = plain.nurb()?;
            out.push((plain, nurb));
        }
        return Ok(out);
    }
    for ((a, _), per) in lead.iter().zip(across) {
        let mut pts = Vec::new();
        for c in &per.points {
            pts.push(c.eval(v, Side::Left)?);
        }
        let mut plain = a.with(pts);
        if !per.weights.is_empty() {
            let mut weights = Vec::new();
            for c in &per.weights {
                let w = c.eval(v, Side::Left)?.x;
                if !w.is_finite() || w <= 0.0 {
                    return Err(invalid(
                        "sections whose curves change too abruptly for one loft through them all: add a section between the two that differ most",
                    ));
                }
                weights.push(w);
            }
            plain.weights = Some(weights);
        }
        let nurb = plain.nurb()?;
        out.push((plain, nurb));
    }
    Ok(out)
}

/// A rail through `points` in order, as a guide rail takes it: a degree-1 curve through them,
/// its knots spaced as the points are in order.
///
/// # Errors
///
/// `InvalidInput` for fewer than two points or a point not finite.
#[allow(clippy::cast_precision_loss)] // indices of a rail's points: far fewer than 2^52
pub fn polyline(points: &[Point3]) -> Result<Curve> {
    let n = points.len();
    if n < 2 {
        return Err(invalid("a guide rail has two or more points"));
    }
    if !points
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
    {
        return Err(invalid("a guide rail's point is not finite"));
    }
    let spans = (n - 1) as f64;
    let mut knots = vec![0.0, 0.0];
    knots.extend((1..n - 1).map(|i| i as f64 / spans));
    knots.extend([1.0, 1.0]);
    Plain {
        degree: 1,
        knots,
        points: points.to_vec(),
        weights: None,
    }
    .curve()
}

/// A section curve given as homogeneous numbers as a [`Plain`]: each point's coordinates over its
/// weight.
fn plain_of(c: &SectionCurve) -> Result<Plain> {
    crate::sweep::loft_sections::runs::check(c)?;
    let (points, weights) = c
        .points
        .iter()
        .map(|h| (Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]), h[3]))
        .unzip();
    Ok(Plain {
        degree: c.degree,
        knots: c.knots.clone(),
        points,
        weights: Some(weights),
    })
}

/// A [`Plain`] as homogeneous numbers.
fn section_curve(p: &Plain) -> SectionCurve {
    let points = p
        .points
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let w = p
                .weights
                .as_ref()
                .and_then(|w| w.get(i))
                .copied()
                .unwrap_or(1.0);
            [q.x * w, q.y * w, q.z * w, w]
        })
        .collect();
    SectionCurve {
        degree: p.degree,
        knots: p.knots.clone(),
        points,
    }
}

/// Every column of a loft's section curves (`columns[k][s]`, curve `k` of section `s`, each
/// column's curves paired: one degree and one knot vector) given the control points a warp by
/// `rails` guide rails moves, as [`loft_rails`] gives them before it warps its stations: at least
/// `WARP_SPANS` (8) or `rails` even spans per curve, a column whose first curve is a straight
/// line raised to a cubic first. Each curve is the same curve, its parameters unchanged, and the
/// columns' curves still pair. For a caller that makes a loft's stations itself and warps them
/// with [`warp_rail_station`].
///
/// # Errors
///
/// `InvalidInput` for a curve that is not a valid clamped NURBS curve or a column whose curves
/// do not pair.
pub fn refine_for_rails(
    columns: &[Vec<SectionCurve>],
    rails: usize,
) -> Result<Vec<Vec<SectionCurve>>> {
    let spans = WARP_SPANS.max(rails);
    columns
        .iter()
        .map(|column| {
            let plains = column.iter().map(plain_of).collect::<Result<Vec<_>>>()?;
            if let Some(first) = plains.first() {
                if plains.iter().any(|p| !first.pairs(p)) {
                    return Err(invalid("a column of loft section curves that do not pair"));
                }
            }
            Ok(refine_column(&plains, spans)?
                .iter()
                .map(section_curve)
                .collect())
        })
        .collect()
}

/// A station's curves moved so that its points guided by three or more rails land on them, as
/// [`loft_rails`] warps its stations (module docs): `pairs` holds each guided point, at wire
/// parameter `gs` (the curve's index plus the fraction of its parameter range), with its rail's
/// point; `normal` is the station's plane's normal and `size` the loft's size. The curves keep
/// their degree, knots and weights; give them spans first ([`refine_for_rails`]). `leaning` is
/// [`RailLoftOptions::leaning_warp`].
///
/// # Errors
///
/// `InvalidInput` for fewer than three rails, counts that disagree or a value not finite, guided
/// points along one line (the rails have to surround the station), or rails too close together
/// to follow.
pub fn warp_rail_station(
    station: &[SectionCurve],
    gs: &[f64],
    pairs: &[(Point3, Point3)],
    normal: Vec3,
    size: f64,
    leaning: bool,
) -> Result<Vec<SectionCurve>> {
    let finite = |p: &Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if !(3..=MAX_RAILS).contains(&pairs.len())
        || gs.len() != pairs.len()
        || !gs.iter().all(|g| g.is_finite())
        || !pairs.iter().all(|(p, q)| finite(p) && finite(q))
        || !size.is_finite()
        || size <= 0.0
    {
        return Err(invalid("a station warped by three to sixteen guide rails"));
    }
    if !(normal.x.is_finite() && normal.y.is_finite() && normal.z.is_finite()) {
        return Err(invalid("a station's plane's normal is not finite"));
    }
    let normal = normal
        .unitize()
        .map_err(|_| invalid("a station's plane's normal of no length"))?;
    let plains = station.iter().map(plain_of).collect::<Result<Vec<_>>>()?;
    Ok(warp_station(&plains, gs, pairs, normal, size, leaning)?
        .iter()
        .map(section_curve)
        .collect())
}

/// The planes a loft's stations keep ([`side_planes()`]; module docs), as [`loft_rails`] finds
/// them: `columns[k][s]` is curve `k` of section `s` (each column's curves paired), `rails` each
/// guide rail's control points (a polyline rail's points), `size` the loft's size (the diagonal
/// of its sections' control points). Empty for three or more rails, whose stations are warped.
/// For a caller that makes a loft's stations itself and moves them with [`move_rail_station`].
/// It never refuses a loft: a column with a curve that is not a valid clamped NURBS curve, or a
/// value not finite, keeps no plane.
#[must_use]
pub fn loft_side_planes(
    columns: &[Vec<SectionCurve>],
    rails: &[Vec<Point3>],
    size: f64,
) -> Vec<SidePlane> {
    let points: Vec<Vec<Vec<Point3>>> = columns
        .iter()
        .filter_map(|column| {
            column
                .iter()
                .map(|c| Some(plain_of(c).ok()?.points))
                .collect::<Option<Vec<_>>>()
        })
        .collect();
    side_planes(&points, rails, size)
}

/// A station's curves moved so that its points guided by one or two rails land on them, as
/// [`loft_rails`] moves its stations (module docs): `pairs` holds each guided point with its
/// rail's point, `middle` is the station's middle (its curves' centroid by length), `dir` the
/// loft's unit direction there, `size` the loft's size and `planes` the planes the loft keeps
/// ([`loft_side_planes`]): turned about `dir` and sized, or with them sized along and across them
/// where the geometry certifies that this lands the guided points and keeps every plane, decided
/// before the move is built (else turned; [`mod@side_planes`], "What a kept move guarantees" and
/// "When the station turns instead"). The curves keep their degree, knots and weights. The
/// station is not certified against the rails here: its guided points land within the bound of
/// the move it gets (a kept move's, or the rounding of the turn's size and lean, stated there),
/// and [`loft_rails`] bounds every guided edge against its rail after its stations are made.
///
/// # Errors
///
/// `InvalidInput` for a value not finite, `dir` not of unit length (within `1e-9`; it is then
/// taken as its unit vector), a plane's normal not of unit length, planes in more than two
/// directions, not one or two rails, rails through the station's middle or meeting (the
/// station would shrink to nothing); those of the curves' checks.
pub fn move_rail_station(
    station: &[SectionCurve],
    pairs: &[(Point3, Point3)],
    middle: Point3,
    dir: Vec3,
    fit: RailFit,
    size: f64,
    planes: &[SidePlane],
) -> Result<Vec<SectionCurve>> {
    let finite = |p: &Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    let all_finite = pairs.iter().all(|(p, q)| finite(p) && finite(q))
        && finite(&middle)
        && finite(&dir)
        && size.is_finite()
        && size > 0.0
        && planes
            .iter()
            .all(|p| finite(&p.origin) && finite(&p.normal));
    if !all_finite {
        return Err(invalid(
            "a loft station moved by its rails: a value not finite",
        ));
    }
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !((dir.length() - 1.0).abs() <= 1e-9) {
        return Err(invalid("a loft's direction at a station is a unit vector"));
    }
    // A direction within 1e-9 of unit length is taken as its unit vector, as [`loft_rails`]
    // gives its own: the turn reads the chord's part across it, and a direction 4e-10 too long
    // leaves a short chord nearly along it with a part across that runs back against it.
    let dir = dir
        .unitize()
        .map_err(|_| invalid("a loft's direction at a station is a unit vector"))?;
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !planes
        .iter()
        .all(|p| (p.normal.length() - 1.0).abs() <= 1e-9)
    {
        return Err(invalid("a plane a loft keeps has a unit normal"));
    }
    if !planes.is_empty() && directions(planes).is_none() {
        return Err(invalid(
            "the planes a loft keeps run in one or two directions",
        ));
    }
    let map = station_map(pairs, planes, middle, dir, fit, size)?;
    station
        .iter()
        .map(|c| {
            let plain = plain_of(c)?;
            let moved = plain.with(plain.points.iter().map(|p| map.apply(*p)).collect());
            Ok(section_curve(&moved))
        })
        .collect()
}

/// A 3D circular arc from `start` about `center` and `axis` turning by `sweep` radians as a
/// clamped rational quadratic NURBS curve on `[0, 1]`: `(knots, ctrl)` where each control point
/// is homogeneous `[x * w, y * w, z * w, w]`.
///
/// # Errors
///
/// `InvalidInput` for a non-finite coordinate or sweep, a zero axis or radius, a radius vector
/// parallel to the axis, or a zero or more-than-full-turn sweep.
pub fn arc_nurbs(
    start: Point3,
    center: Point3,
    axis: Vec3,
    sweep: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>)> {
    if ![
        start.x, start.y, start.z, center.x, center.y, center.z, axis.x, axis.y, axis.z, sweep,
    ]
    .iter()
    .all(|v| v.is_finite())
    {
        return Err(invalid("a loft section arc is not finite"));
    }
    let k = axis
        .unitize()
        .map_err(|_| invalid("a loft section arc axis has no length"))?;
    let r_vec = start - center;
    let radius = r_vec.length();
    let x = r_vec
        .unitize()
        .map_err(|_| invalid("a loft section arc has no radius"))?;
    let y = k.cross(x);
    let tau = std::f64::consts::TAU;
    let half_pi = std::f64::consts::FRAC_PI_2;
    if radius <= 0.0 || sweep == 0.0 || sweep.abs() > tau * (1.0 + 1e-9) {
        return Err(invalid(
            "an arc with no radius or turn, or turning more than once",
        ));
    }
    if y.length() <= 1e-12 {
        return Err(invalid("a loft section arc axis lies along its radius"));
    }
    let sweep = sweep.abs().min(tau).copysign(sweep);
    let m = (sweep.abs() / half_pi - 1e-9).ceil().max(1.0) as usize;
    let d = sweep / m as f64;
    let w = det::cos(d / 2.0);
    let at = |a: f64, r: f64| {
        let (s, c) = det::sin_cos(a);
        center + x * (r * c) + y * (r * s)
    };
    let p0 = at(0.0, radius);
    let mut ctrl = vec![[p0.x, p0.y, p0.z, 1.0]];
    let mut knots = vec![0.0, 0.0, 0.0];
    for j in 0..m {
        let a0 = d * j as f64;
        let pm = at(a0 + d / 2.0, radius / w);
        ctrl.push([pm.x * w, pm.y * w, pm.z * w, w]);
        let p1 = at(a0 + d, radius);
        ctrl.push([p1.x, p1.y, p1.z, 1.0]);
        let u = (j + 1) as f64 / m as f64;
        if j + 1 < m {
            knots.extend([u, u]);
        } else {
            knots.extend([1.0, 1.0, 1.0]);
        }
    }
    Ok((knots, ctrl))
}

/// A knot vector as its distinct knots and their multiplicities.
fn unique(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let mut values: Vec<f64> = Vec::new();
    let mut mults: Vec<usize> = Vec::new();
    for &u in knots {
        match (values.last(), mults.last_mut()) {
            (Some(&last), Some(m)) if last == u => *m += 1,
            _ => {
                values.push(u);
                mults.push(1);
            }
        }
    }
    (values, mults)
}

/// The eight-point Gauss-Legendre rule on `[-1, 1]` (SolidCraft's centroid's).
const GAUSS_8: [(f64, f64); 8] = [
    (-0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
    (-0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
];

/// The middle of a station (its curves): the centroid of its curves by length, each knot
/// span by eight-point Gauss-Legendre (SolidCraft's `centroid`).
fn centroid(curves: &[(Plain, NurbCurve)]) -> Result<Point3> {
    let (mut sum, mut length) = (Vec3::ZERO, 0.0);
    for (plain, nurb) in curves {
        let (Some(&lo), Some(&hi)) = (
            plain.knots.get(plain.degree),
            plain.knots.get(plain.points.len()),
        ) else {
            return Err(invalid("a curve's knots"));
        };
        for w in plain.knots.windows(2) {
            let [k0, k1] = *w else {
                continue;
            };
            let (a, b) = (k0.max(lo), k1.min(hi));
            if b <= a {
                continue;
            }
            let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
            for (x, wt) in GAUSS_8 {
                let d = nurb.derivs(mid + half * x, Side::Left, 1)?;
                let (Some(&p), Some(&dp)) = (d.first(), d.get(1)) else {
                    return Err(invalid("a curve's derivative"));
                };
                let ds = wt * half * dp.length();
                sum += p * ds;
                length += ds;
            }
        }
    }
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(length > 0.0) {
        return Err(invalid("a section with no length"));
    }
    Ok(sum * (1.0 / length))
}

/// A wire parameter `f` of the way from `g0` to `g1`; round a closed wire of `n` curves the
/// shorter way (SolidCraft's `interpolate_g`).
fn interpolate_g(g0: f64, g1: f64, f: f64, n: usize, closed: bool) -> f64 {
    #[allow(clippy::cast_precision_loss)] // at most MAX_CURVES
    let n = n as f64;
    if !closed {
        return (g0 + f * (g1 - g0)).clamp(0.0, n);
    }
    let mut d = g1 - g0;
    if d > n / 2.0 {
        d -= n;
    } else if d < -n / 2.0 {
        d += n;
    }
    (g0 + f * d).rem_euclid(n)
}

/// Where two rails' guided points pass each other in one span of a loft, as fractions of
/// the span: empty when they keep their order. The scale fit is singular there unless the rails
/// themselves are at one point too, and so is the stretch fit, whose size along the chord is the
/// scale's `|r| / |a|` below. Which way round the curves run, and which rail is first, change
/// neither whether the parameters meet nor where.
/// `ends[r]` is rail `r`'s wire parameter on the first and last sections, each with `curves`
/// curves. The parameters are those used by the station fit, after section pairing.
///
/// In the section plane the similarity takes the chord `a` between the guided points onto
/// the chord `r` between their rail targets: its complex multiplier is `r / a`. If the guided
/// parameters meet, `a` vanishes and this fit is singular. Inside a smooth section piece the
/// chord changes direction by half a turn through that zero; at a corner its one-sided
/// directions differ, but it still vanishes. Where `r` vanishes with it, as for two rails that
/// cross there, `r / a` stays finite on both sides: that is the caller's to ask, of the rails'
/// points at the fractions returned. A large positive scale with no passing gives none.
///
/// The station interpolates *wire parameters*, not distances along the rails. Each lifted
/// parameter is affine in the span fraction even for curved rails and rational sections.
/// Their difference therefore meets a multiple of `curves` exactly when its two ends
/// straddle that multiple (zero alone on an open wire). Compare the lifts as (whole laps,
/// parameter) pairs: integer comparisons and comparisons of the supplied finite doubles
/// decide exactly whether they pass, without adding a lap in floating point or sampling the
/// span. The fraction itself is rounded.
///
/// # Errors
///
/// `InvalidInput` for a count or parameter outside its range.
pub fn scale_rails_pass(ends: [[f64; 2]; 2], curves: usize, closed: bool) -> Result<Vec<f64>> {
    if !(1..=MAX_CURVES).contains(&curves) {
        return Err(invalid("a rail span's section curve count"));
    }
    #[allow(clippy::cast_precision_loss)] // at most MAX_CURVES
    let n = curves as f64;
    if !ends.iter().flatten().all(|g| (0.0..=n).contains(g)) {
        return Err(invalid(
            "a rail span's guided parameter outside its section",
        ));
    }
    let [[a0, a1], [b0, b1]] = ends;
    // Exactly the shorter-way choice of `interpolate_g`, including its half-lap tie.
    let lap = |g0: f64, g1: f64| -> i32 {
        if closed && g1 - g0 > n / 2.0 {
            -1
        } else {
            i32::from(closed && g1 - g0 < -n / 2.0)
        }
    };
    let lift = |g: f64, lap: i32| {
        if g == n {
            (lap + 1, 0.0)
        } else {
            (lap, if g == 0.0 { 0.0 } else { g })
        }
    };
    let compare = |a: (i32, f64), b: (i32, f64)| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1));
    let apart = |a: (i32, f64), b: (i32, f64)| (f64::from(a.0 - b.0) * n + (a.1 - b.1)).abs();
    let (al, bl) = (lap(a0, a1), lap(b0, b1));
    let mut passes = Vec::new();
    // Each shorter-way lift moves by at most half a lap. The difference starts within
    // one lap of zero and ends within two, so these are all possible whole-lap crossings.
    let laps = if closed { -2..=2 } else { 0..=0 };
    for offset in laps {
        let (a_start, b_start) = (lift(a0, 0), lift(b0, offset));
        let (a_end, b_end) = (lift(a1, al), lift(b1, bl + offset));
        let (start, end) = (compare(a_start, b_start), compare(a_end, b_end));
        if start.is_eq() {
            passes.push(0.0);
        } else if end.is_eq() {
            passes.push(1.0);
        } else if start != end {
            let (before, after) = (apart(a_start, b_start), apart(a_end, b_end));
            let whole = before + after;
            // gaps too small to survive the lap's rounding leave no fraction of their own
            passes.push(if whole > 0.0 { before / whole } else { 0.5 });
        }
    }
    Ok(passes)
}

/// The point at wire parameter `g` of a station's curves.
fn wire_point(curves: &[(Plain, NurbCurve)], g: f64) -> Result<Point3> {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // floored, clamped
    let k = (g.floor().max(0.0) as usize).min(curves.len().saturating_sub(1));
    let (plain, nurb) = curves.get(k).ok_or_else(|| invalid("a section's curves"))?;
    #[allow(clippy::cast_precision_loss)] // at most MAX_CURVES
    let f = g - k as f64;
    plain.point_at(nurb, f)
}

/// A station's curves, and per rail its parameter and point there.
pub(crate) type StationAt = (Vec<Plain>, Vec<(f64, Point3)>);

/// A station of the plain loft at loft parameter `v`, before the rails move it: its curves and
/// its plane's normal, and per rail the point it guides with the rail's point there, its wire
/// parameter, and the rail's crossing.
struct Guided {
    v: f64,
    station: Vec<(Plain, NurbCurve)>,
    normal: Vec3,
    pairs: Vec<(Point3, Point3)>,
    gs: Vec<f64>,
    hits: Vec<(f64, Point3)>,
}

/// An affine move: `x` goes to `to + m (x - from)`.
struct Affine {
    from: Point3,
    to: Point3,
    m: Map,
}

impl Affine {
    fn apply(&self, x: Point3) -> Point3 {
        self.to + apply(&self.m, x - self.from)
    }
}

/// The move putting a station's guided points on the rails (`pairs`: each guided point with
/// its rail's point), the station's middle `middle`, the loft's unit direction there `dir`,
/// `size` the loft's size (module docs). With `planes` (the planes the loft keeps,
/// [`side_planes()`]) the station is sized along and across them instead of turned where the
/// geometry certifies that this lands the guided points and keeps the planes ([`kept_map`],
/// decided before it builds a move); else, and always first for its refusals, it is turned
/// ([`turn_map`]).
fn station_map(
    pairs: &[(Point3, Point3)],
    planes: &[SidePlane],
    middle: Point3,
    dir: Vec3,
    fit: RailFit,
    size: f64,
) -> Result<Affine> {
    let turn = turn_map(pairs, middle, dir, fit, size)?;
    Ok(kept_map(pairs, planes, middle, dir, fit, size).unwrap_or(turn))
}

/// The station turned about the loft's direction `dir` and sized about its middle (one rail) or
/// with the line between the rails (two), leaning along `dir` (SolidCraft's `station_map`;
/// module docs).
///
/// The chord `a` (from the middle to the guided point, or between the two guided points) has the
/// part `ap` across `dir`, of unit way `u0`; the rail's chord `r` has `rp`. The move multiplies
/// its size and its lean by `a . u0`, so both are taken over that number, the chord's own
/// measure of its part across: the chord's part across then goes to `rp` and its lead to the
/// rail's lead whatever rounding `ap` carries. (`|ap|` is the same number in exact arithmetic
/// and not in rounding: `ap` is what is left of `a` when its part along `dir` cancels, and a
/// `dir` that is a unit vector only to the last bit leaves it a little along `dir`, which `a`
/// multiplies by its whole length. Divided by `|ap|`, a chord of 200 running 3e-4 across a
/// `dir` of (1e-9, 1, 0), with a lead of 300, landed 1.3e-4 off its rail.) What is left is the
/// rounding of the move's products with the chord: the guided points land within
/// `16 EPSILON reach (1 + k + |lean|)` of their rails' points, for the size `k`
/// (`|rp| / (a . u0)`), the lean (the lead over `a . u0`, none with one rail) and `reach` the
/// longest of the loft's size and the two chords, and the rounding of the point as stored
/// ([`mod@side_planes`], "What a kept move guarantees"). A chord whose own measure across is not
/// positive has nothing across `dir` to size, as one within `1e-6` of the loft's size.
fn turn_map(
    pairs: &[(Point3, Point3)],
    middle: Point3,
    dir: Vec3,
    fit: RailFit,
    size: f64,
) -> Result<Affine> {
    let (from, to, a, r, two) = match pairs {
        [(p, q)] => (middle, middle, *p - middle, *q - middle, false),
        [(p1, q1), (p2, q2)] => (*p1, *q1, *p2 - *p1, *q2 - *q1, true),
        _ => return Err(invalid("a loft takes one or two guide rails")),
    };
    let flat = |v: Vec3| v - dir * v.dot(dir);
    let (ap, rp) = (flat(a), flat(r));
    let tiny = 1e-6 * size.max(1e-9);
    let (Ok(u0), Ok(u1)) = (ap.unitize(), rp.unitize()) else {
        return Err(shrinks(two));
    };
    let across = a.dot(u0);
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(ap.length() > tiny && rp.length() > tiny && across > 0.0) {
        return Err(shrinks(two));
    }
    let mut m = rail_frame(dir, u0, dir, u1, rp.length() / across, fit);
    let lead = (r - a).dot(dir);
    if two {
        let lean = lead / across;
        for (col, e) in m.iter_mut().zip([Vec3::X, Vec3::Y, Vec3::Z]) {
            *col += dir * (lean * e.dot(u0));
        }
    }
    let shift = if two { Vec3::ZERO } else { dir * lead };
    Ok(Affine {
        from,
        to: to + shift,
        m,
    })
}

fn shrinks(two: bool) -> SolidError {
    invalid(if two {
        "the two guide rails come together between the sections: the loft would shrink to nothing"
    } else {
        "a guide rail runs through the middle of the loft: it has to guide a point of the sections away from their middle"
    })
}

/// Where a rail meets a section: the guided point as a wire parameter, the nudge onto it from
/// the rail's hit, and the rail's parameter and point there.
#[derive(Clone, Copy)]
struct Anchor {
    g: f64,
    nudge: Vec3,
    t: f64,
    hit: Point3,
}

/// Rejects two guide rails whose physical on-section anchor points (`hit + nudge`) coincide
/// on any section.
fn check_distinct_anchors(anchors: &[Vec<Anchor>], size: f64) -> Result<()> {
    let two = anchors.len() == 2;
    let same_point = 1e-12 * size.max(1e-9);
    for (r, a) in anchors.iter().enumerate() {
        for b in anchors.iter().skip(r + 1) {
            for (p, q) in a.iter().zip(b) {
                let on_p = p.hit + p.nudge;
                let on_q = q.hit + q.nudge;
                if on_p.distance(on_q) <= same_point {
                    return Err(invalid(if two {
                        "the two guide rails meet a section at the same point"
                    } else {
                        "the guide rails meet a section at the same point"
                    }));
                }
            }
        }
    }
    Ok(())
}

/// The loft's sections as plain curves and the construction of its stations.
struct Loft<'a> {
    sections: Vec<Vec<(Plain, NurbCurve)>>,
    sources: &'a [SpaceRailSection<'a>],
    rails: &'a [&'a Curve],
    opts: &'a RailLoftOptions,
    along: Vec<f64>,
    /// Per curve, its control points' curves across the sections (none for two sections).
    across: Vec<Across>,
    /// The plain loft where some neighbouring sections are equal, instead of `across`.
    held: Option<HeldSections>,
    normals: Vec<Vec3>,
    anchors: Vec<Vec<Anchor>>,
    /// The planes its stations keep ([`side_planes()`]).
    planes: Vec<SidePlane>,
    /// Contact changes of the whole-height turned construction, in its only section span.
    contacts: Vec<f64>,
    size: f64,
    /// One rail, guiding each section at its middle: the stations move with it (module docs).
    centred: bool,
    /// The certificate's tolerance in mm, from `opts.tolerance` at this loft's size.
    tolerance: f64,
}

impl<'a> Loft<'a> {
    fn new(
        k: &Kernel,
        sources: &'a [SpaceRailSection<'a>],
        rails: &'a [&'a Curve],
        opts: &'a RailLoftOptions,
    ) -> Result<Self> {
        let count = sources.len();
        if !(2..=MAX_SECTIONS).contains(&count) {
            return Err(invalid("a railed loft runs through 2 to 100 sections"));
        }
        if !(1..=MAX_RAILS).contains(&rails.len()) {
            return Err(invalid("a loft takes 1 to 16 guide rails"));
        }
        if !opts.tolerance.is_valid() {
            return Err(invalid("a railed loft's tolerance is finite and positive"));
        }
        if !(1..=3).contains(&opts.degree) {
            return Err(invalid("a loft's skin degree is 1 to 3"));
        }
        for source in sources {
            check_section_curves(&source.curves)?;
        }
        // Admit planar crossings on the original curves before exact covering or warp
        // refinement. Keep the crossings; wire parameters are resolved below on the
        // compatible representation, whose parametrisation can differ.
        // A rail meets a section within the loft's tolerance, never finer than the body's: a
        // polyline rail crosses a plane on a chord, a hair off the section's curve (#22555).
        // The tolerance resolves at the size of the given sections, as it does below.
        let reach = {
            let mut plains = Vec::new();
            for source in sources {
                let mut curves = Vec::new();
                for c in &source.curves {
                    let plain = Plain::of(c)?;
                    let nurb = plain.nurb()?;
                    curves.push((plain, nurb));
                }
                plains.push(curves);
            }
            let loft = opts.tolerance.resolve(size_of(&plains)?);
            let body = k.tolerances.zone_tol_3d;
            if loft.is_finite() {
                body.max(loft)
            } else {
                body
            }
        };
        let mut planar_hits = Vec::new();
        let admission = (|| {
            for rail in rails {
                let mut hits = Vec::new();
                for source in sources {
                    let hit = if let Some((origin, normal)) = source.plane {
                        let crossings = rail_crossings_all(k, rail, origin, normal)?;
                        let mut matches = Vec::new();
                        for (t, hit) in crossings {
                            let (_, _, distance) =
                                closest_on_section(k, &source.curves, None, hit)?;
                            if distance <= reach {
                                matches.push((t, hit));
                            }
                        }
                        match matches.as_slice() {
                            [] => {
                                return Err(invalid(
                                    "a guide rail crosses a section's plane away from its curves: a rail has to pass through every section",
                                ));
                            }
                            [(t, hit)] => Some((*t, *hit)),
                            _ => {
                                return Err(invalid(
                                    "a guide rail that crosses a station's plane more than once",
                                ));
                            }
                        }
                    } else {
                        None
                    };
                    hits.push(hit);
                }
                planar_hits.push(hits);
            }
            Ok(())
        })();
        let given: Vec<&[&Curve]> = sources.iter().map(|s| s.curves.as_slice()).collect();
        let mut sections = paired_sections(
            &given,
            "a loft along guide rails between sections whose curves do not pair (their kinds, degrees or knots differ)",
            admission,
        )?;
        let n = sections.first().map_or(0, Vec::len);
        let size = size_of(&sections)?;
        let tolerance = opts.tolerance.resolve(size);
        if !(tolerance.is_finite() && tolerance > 0.0) {
            return Err(invalid("a railed loft's tolerance is finite and positive"));
        }
        // three or more rails warp their stations: each curve is given the spans the warp moves,
        // and at least one control point per rail, or the solve through the curves is singular
        if rails.len() >= 3 {
            let spans = WARP_SPANS.max(rails.len());
            let columns = sections.first().map_or(0, Vec::len);
            for k in 0..columns {
                let at: Vec<usize> = (0..sections.len())
                    .filter(|&i| sections.get(i).is_some_and(|s| s.len() > k))
                    .collect();
                let column: Vec<Plain> = at
                    .iter()
                    .filter_map(|&i| sections.get(i).and_then(|s| s.get(k)))
                    .map(|(p, _)| p.clone())
                    .collect();
                for (&i, plain) in at.iter().zip(refine_column(&column, spans)?) {
                    if let Some((p, nurb)) = sections.get_mut(i).and_then(|s| s.get_mut(k)) {
                        *nurb = plain.nurb()?;
                        *p = plain;
                    }
                }
            }
        }
        // the sections' parameters: the mean distance between their curves' starts
        let mut along = vec![0.0];
        for w in sections.windows(2) {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else {
                continue;
            };
            let mut step = 0.0;
            for ((pa, _), (pb, _)) in a.iter().zip(b) {
                if let (Some(x), Some(y)) = (pa.points.first(), pb.points.first()) {
                    step += x.distance(*y);
                }
            }
            #[allow(clippy::cast_precision_loss)] // at most MAX_CURVES
            let step = step / n as f64;
            along.push(along.last().copied().unwrap_or(0.0) + step);
        }
        let total = along.last().copied().unwrap_or(0.0);
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        let apart = total > 1e-9
            && along.windows(2).all(|w| match *w {
                [a, b] => b - a > 1e-9 * total,
                _ => true,
            });
        if !apart {
            return Err(invalid("two loft sections sit on top of each other"));
        }
        for u in &mut along {
            *u /= total;
        }
        let across = across_curves(&sections, &along)?;
        let held = if opts.homogeneous_spacing {
            None
        } else {
            let points: Vec<SectionPoints> = sections
                .iter()
                .map(|s| s.iter().map(|(c, _)| c.weighted_points()).collect())
                .collect();
            HeldSections::of(&points, &along)?
        };
        let planes = if rails.len() <= 2 {
            let columns: Vec<Vec<Vec<Point3>>> = (0..n)
                .map(|k| {
                    sections
                        .iter()
                        .filter_map(|s| s.get(k))
                        .map(|(p, _)| p.points.clone())
                        .collect()
                })
                .collect();
            // a rail with no plain form (no NURBS form) keeps no plane, and the loft none
            rails
                .iter()
                .map(|r| Plain::of(r).ok().map(|p| p.points))
                .collect::<Option<Vec<_>>>()
                .map_or_else(Vec::new, |rail_points| {
                    side_planes(&columns, &rail_points, size)
                })
        } else {
            Vec::new()
        };
        let mut loft = Self {
            sections,
            sources,
            rails,
            opts,
            along,
            across,
            held,
            normals: Vec::new(),
            anchors: Vec::new(),
            planes,
            contacts: Vec::new(),
            size,
            centred: false,
            tolerance,
        };
        // the sections' normals, turned to agree with the previous section's; a 3D section
        // without a plane takes the plain loft's run direction there
        let mut normals: Vec<Vec3> = Vec::with_capacity(count);
        for (i, s) in sources.iter().enumerate() {
            let nn = if let Some((_, n)) = s.plane {
                n.unitize()
                    .map_err(|_| invalid("a section plane's normal of no length"))?
            } else {
                let v = *loft.along.get(i).ok_or_else(|| invalid("sections"))?;
                loft.middle(v)?.1
            };
            let prev = normals.last().copied().unwrap_or(nn);
            normals.push(if nn.dot(prev) < 0.0 { nn * -1.0 } else { nn });
        }
        loft.normals = normals;
        loft.anchors = loft.anchor_rails(k, &planar_hits)?;
        if loft.guides_pass_apart(k)? {
            return Err(invalid(if opts.fit == RailFit::Scale {
                "the two guide rails pass each other round the sections: the loft's scale fit would turn over"
            } else {
                "the points the two guide rails guide pass each other on the outline while the rails are apart: the loft's stretch fit has no size there, so the rails have to keep their order round the outline"
            }));
        }
        // Decide once over the height, not independently at the stations. Otherwise a
        // component of the guided chord can vanish between stations and the kept map
        // approaches a pole before switching to the turn (and back again).
        if loft.kept_chord_loses_direction(k)? {
            loft.planes.clear();
            let ends: Vec<[f64; 2]> = loft
                .anchors
                .iter()
                .filter_map(|a| match a.as_slice() {
                    [a, b] => Some([a.g, b.g]),
                    _ => None,
                })
                .collect();
            loft.contacts = guide_contact_stations(&ends, n, opts.closed)?;
        }
        loft.centred = loft.guided_at_the_middles()?;
        Ok(loft)
    }

    /// The shared whole-height decision, with the anchors found by this loft.
    fn kept_chord_loses_direction(&self, k: &Kernel) -> Result<bool> {
        let [a, b] = self.anchors.as_slice() else {
            return Ok(false);
        };
        let ([a0, a1], [b0, b1]) = (a.as_slice(), b.as_slice()) else {
            return Ok(false);
        };
        kept_direction_lost(
            k,
            &self.sections,
            [[a0.g, a1.g], [b0.g, b1.g]],
            self.opts.closed,
            &self.planes,
        )
    }

    /// Whether the points two rails guide pass each other somewhere on the way, at a height
    /// where the rails themselves are apart ([`scale_rails_pass`]).
    fn guides_pass_apart(&self, k: &Kernel) -> Result<bool> {
        let [a, b] = self.anchors.as_slice() else {
            return Ok(false);
        };
        let curves = self.sections.first().map_or(0, Vec::len);
        for (i, (a, b)) in a.windows(2).zip(b.windows(2)).enumerate() {
            k.check_cancelled(OP)?;
            let ([a0, a1], [b0, b1]) = (a, b) else {
                continue;
            };
            for f in scale_rails_pass([[a0.g, a1.g], [b0.g, b1.g]], curves, self.opts.closed)? {
                if !self.rails_cross(k, i, f)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether two rails are at one point, within the loft's tolerance, `f` of the way across
    /// span `i`.
    fn rails_cross(&self, k: &Kernel, i: usize, f: f64) -> Result<bool> {
        let guided = self.guided(k, i, f)?;
        let reach = k.tolerances.zone_tol_3d.max(self.tolerance);
        Ok(match guided.pairs.as_slice() {
            [(_, a), (_, b)] => a.distance(*b) <= reach,
            _ => false,
        })
    }

    /// Whether there is one rail and, at every section, the point it guides is the section's
    /// middle across the loft's direction, within `1e-6` of the loft's size.
    fn guided_at_the_middles(&self) -> Result<bool> {
        let [anchors] = self.anchors.as_slice() else {
            return Ok(false);
        };
        let tiny = 1e-6 * self.size.max(1e-9);
        for ((anchor, section), &v) in anchors.iter().zip(&self.sections).zip(&self.along) {
            let (mid, dir) = self.middle(v)?;
            let a = wire_point(section, anchor.g)? - mid;
            if (a - dir * a.dot(dir)).length() > tiny {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Where each rail meets each section (module docs).
    fn anchor_rails(
        &self,
        k: &Kernel,
        planar_hits: &[Vec<Option<(f64, Point3)>>],
    ) -> Result<Vec<Vec<Anchor>>> {
        let reach = k.tolerances.zone_tol_3d.max(self.tolerance);
        let any_space = self.sources.iter().any(|s| s.plane.is_none());
        let mut out = Vec::new();
        for (rail, hits) in self.rails.iter().zip(planar_hits) {
            let rail_plain_nurb = if any_space {
                let p = Plain::of(rail)?;
                let n = p.nurb()?;
                Some((p, n))
            } else {
                None
            };
            let mut anchors = Vec::new();
            for ((s, curves), hit) in self.sources.iter().zip(&self.sections).zip(hits) {
                if let Some((t, hit)) = *hit {
                    let (g, on, _) = closest_on_section(k, &s.curves, Some(curves), hit)?;
                    anchors.push(Anchor {
                        g,
                        nudge: on - hit,
                        t,
                        hit,
                    });
                } else {
                    let Some((ref rail_plain, ref rail_nurb)) = rail_plain_nurb else {
                        return Err(invalid("a guide rail"));
                    };
                    let hit_info = anchor_rail_to_curves(
                        k, rail, rail_plain, rail_nurb, &s.curves, curves, reach,
                    )?;
                    if hit_info.distance > reach {
                        return Err(invalid("a guide rail does not pass through every section"));
                    }
                    anchors.push(Anchor {
                        g: hit_info.g,
                        nudge: hit_info.on - hit_info.hit,
                        t: hit_info.t,
                        hit: hit_info.hit,
                    });
                }
            }
            if anchors.len() >= 2 {
                let inc = anchors.windows(2).all(|w| match *w {
                    [a, b] => a.t < b.t,
                    _ => true,
                });
                let dec = anchors.windows(2).all(|w| match *w {
                    [a, b] => a.t > b.t,
                    _ => true,
                });
                if !inc && !dec {
                    return Err(invalid(
                        "a guide rail turns back between sections: it has to run on from one section to the next",
                    ));
                }
            }
            out.push(anchors);
        }
        check_distinct_anchors(&out, self.size)?;
        Ok(out)
    }

    /// The plain loft's control points at `v`, with the first section's weights or, where the
    /// sections' are their own, those at `v`.
    fn plain(&self, v: f64) -> Result<Vec<(Plain, NurbCurve)>> {
        let Some(held) = &self.held else {
            return blend(&self.sections, &self.across, v);
        };
        let lead = self.sections.first().ok_or_else(|| invalid("sections"))?;
        lead.iter()
            .zip(held.at(v)?)
            .zip(&self.across)
            .map(|(((c, _), points), per)| {
                let places = points.iter().map(|p| Point3::new(p[0], p[1], p[2]));
                let mut plain = c.with(places.collect());
                if !per.weights.is_empty() {
                    plain.weights = Some(points.iter().map(|p| p[3]).collect());
                }
                let nurb = plain.nurb()?;
                Ok((plain, nurb))
            })
            .collect()
    }

    /// The plain loft's middle at `v` and its unit direction there (SolidCraft's central
    /// difference over `1e-4`).
    fn middle(&self, v: f64) -> Result<(Point3, Vec3)> {
        let h = 1e-4;
        let d =
            centroid(&self.plain((v + h).min(1.0))?)? - centroid(&self.plain((v - h).max(0.0))?)?;
        let d = d
            .unitize()
            .map_err(|_| invalid("two loft sections sit on top of each other"))?;
        Ok((centroid(&self.plain(v)?)?, d))
    }

    /// The plain loft's station `f` of the way across span `i`, before the rails move it, and
    /// where each rail crosses its plane.
    fn guided(&self, k: &Kernel, i: usize, f: f64) -> Result<Guided> {
        let (Some(&v0), Some(&v1), Some(&n0), Some(&n1)) = (
            self.along.get(i),
            self.along.get(i + 1),
            self.normals.get(i),
            self.normals.get(i + 1),
        ) else {
            return Err(invalid("sections"));
        };
        let v = v0 + f * (v1 - v0);
        let station = self.plain(v)?;
        let normal = (n0 + (n1 - n0) * f)
            .unitize()
            .map_err(|_| invalid("section planes turning through each other"))?;
        let n = station.len();
        let mut pairs = Vec::new();
        let mut gs = Vec::new();
        let mut hits = Vec::new();
        let reach = k.tolerances.zone_tol_3d.max(self.tolerance);
        for (rail, anchors) in self.rails.iter().zip(&self.anchors) {
            let (Some(a0), Some(a1)) = (anchors.get(i), anchors.get(i + 1)) else {
                return Err(invalid("a rail's anchors"));
            };
            let g = interpolate_g(a0.g, a1.g, f, n, self.opts.closed);
            let anchor = wire_point(&station, g)?;
            gs.push(g);
            let (t, hit) = rail_crossing_in(k, rail, anchor, normal, (a0.t, a1.t), reach)?;
            let target = hit + a0.nudge * (1.0 - f) + a1.nudge * f;
            pairs.push((anchor, target));
            hits.push((t, hit));
        }
        Ok(Guided {
            v,
            station,
            normal,
            pairs,
            gs,
            hits,
        })
    }

    /// The station `f` of the way across span `i`, and per rail the point it lands on (the
    /// rail's crossing, nudged) and that crossing's rail parameter.
    fn station(&self, k: &Kernel, i: usize, f: f64) -> Result<StationAt> {
        let Guided {
            v,
            station,
            normal,
            pairs,
            gs,
            hits,
        } = self.guided(k, i, f)?;
        let (mid, dir) = self.middle(v)?;
        let moved = if pairs.len() >= 3 {
            let plains: Vec<Plain> = station.iter().map(|(c, _)| c.clone()).collect();
            warp_station(
                &plains,
                &gs,
                &pairs,
                normal,
                self.size,
                self.opts.leaning_warp,
            )?
        } else {
            let map = match pairs.as_slice() {
                // nothing to turn or size about: the station moves with the rail
                &[(from, to)] if self.centred => Affine {
                    from,
                    to,
                    m: [Vec3::X, Vec3::Y, Vec3::Z],
                },
                _ => station_map(&pairs, &self.planes, mid, dir, self.opts.fit, self.size)?,
            };
            station
                .iter()
                .map(|(c, _)| c.with(c.points.iter().map(|p| map.apply(*p)).collect()))
                .collect()
        };
        Ok((moved, hits))
    }
}

/// Whether two homothetic polygon sections lose a kept sizing direction anywhere between
/// them. `ends[r]` holds rail `r`'s guided wire parameter on the two sections, after pairing,
/// using the same shorter-way interpolation as [`move_rail_station`]'s caller.
/// Other section families return false and retain their existing construction.
/// A true result selects the turned construction over the whole height, before stations
/// are placed; it never asks the caller to refuse the loft.
///
/// # Errors
/// `InvalidInput` for invalid section curves or guided parameters; cancellation is propagated.
pub fn loft_kept_direction_lost(
    k: &Kernel,
    sections: &[Vec<SectionCurve>],
    ends: [[f64; 2]; 2],
    closed: bool,
    planes: &[SidePlane],
) -> Result<bool> {
    if sections.len() != 2 || planes.is_empty() {
        return Ok(false);
    }
    let sections = sections
        .iter()
        .map(|s| {
            s.iter()
                .map(|c| {
                    let plain = plain_of(c)?;
                    let nurb = plain.nurb()?;
                    Ok((plain, nurb))
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    kept_direction_lost(k, &sections, ends, closed, planes)
}

/// Interior stations where a guide changes section curves, including the closed wire's seam.
/// `ends[r]` contains that guide's wire parameters at the two sections. The same shorter-way
/// lift as [`move_rail_station`]'s callers is used in either direction. These are geometric
/// events, rather than points on a refinement grid.
///
/// # Errors
/// `InvalidInput` for a curve count or guided parameter outside the section.
pub fn guide_contact_stations(ends: &[[f64; 2]], curves: usize, closed: bool) -> Result<Vec<f64>> {
    #[allow(clippy::cast_precision_loss)] // checked below against MAX_CURVES
    let count = curves as f64;
    if !(1..=MAX_CURVES).contains(&curves)
        || !ends.iter().flatten().all(|g| (0.0..=count).contains(g))
    {
        return Err(invalid(
            "a rail span's guided parameter outside its section",
        ));
    }
    let mut cuts = Vec::new();
    for &[start, end] in ends {
        let delta = guide_lift(start, end, count, closed);
        if delta == 0.0 {
            continue;
        }
        // A shorter-way lift stays between -one and two laps. Every integer is a
        // contact change; 0 and count represent the same vertex of a closed section.
        #[allow(clippy::cast_possible_wrap)] // at most MAX_CURVES
        let edges = curves as isize;
        for edge in -edges..=2 * edges {
            #[allow(clippy::cast_precision_loss)] // at most 2 * MAX_CURVES
            let f = (edge as f64 - start) / delta;
            if f > 0.0 && f < 1.0 {
                cuts.push(f);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    // Two guides that reach a corner together do so at one height, but for the rounding of the
    // division above. Kept apart, they would leave a piece of no height between them.
    cuts.dedup_by(|later, earlier| *later - *earlier <= CONTACT_ROUNDING);
    Ok(cuts)
}

/// How far apart, as a fraction of the height, two contact changes are still one: the rounding
/// of `(edge - start) / delta`, far below any tolerance of the skin.
const CONTACT_ROUNDING: f64 = 1e-12;

/// The evenly spaced interior stations `even` and the guides' `contacts`
/// ([`guide_contact_stations`]) as one rising list, and where the contacts are in it. An even
/// station closer to a contact than a hundredth of the even step is left out: the contact's own
/// row stands there, and two rows that close would leave a piece of almost no height.
#[must_use]
pub fn stations_with_contacts(even: &[f64], contacts: &[f64]) -> (Vec<f64>, Vec<usize>) {
    #[allow(clippy::cast_precision_loss)] // a loft's stations are a few hundred at most
    let near = 0.01 / (even.len() as f64 + 1.0);
    let mut all: Vec<(f64, bool)> = even
        .iter()
        .filter(|f| contacts.iter().all(|c| (*c - **f).abs() >= near))
        .map(|f| (*f, false))
        .chain(contacts.iter().map(|c| (*c, true)))
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let places = all
        .iter()
        .enumerate()
        .filter_map(|(i, (_, contact))| contact.then_some(i))
        .collect();
    (all.into_iter().map(|(f, _)| f).collect(), places)
}

fn guide_lift(start: f64, end: f64, count: f64, closed: bool) -> f64 {
    let delta = end - start;
    if closed && delta > count * 0.5 {
        delta - count
    } else if closed && delta < -count * 0.5 {
        delta + count
    } else {
        delta
    }
}

/// Shared by the kernel loft and the station-building adapter. Homothety makes the frame
/// constant, and each polygon guide is quadratic on every edge/height piece.
fn kept_direction_lost(
    k: &Kernel,
    sections: &[Vec<(Plain, NurbCurve)>],
    ends: [[f64; 2]; 2],
    closed: bool,
    planes: &[SidePlane],
) -> Result<bool> {
    let [a, b] = sections else {
        return Ok(false);
    };
    if planes.is_empty() || !homothetic_lines(a, b) {
        return Ok(false);
    }
    let [[ag0, ag1], [bg0, bg1]] = ends;
    let n = a.len();
    #[allow(clippy::cast_precision_loss)] // at most MAX_CURVES
    let count = n as f64;
    if !(1..=MAX_CURVES).contains(&n) || !ends.iter().flatten().all(|g| (0.0..=count).contains(g)) {
        return Err(invalid(
            "a rail span's guided parameter outside its section",
        ));
    }
    let guides = [
        (ag0, guide_lift(ag0, ag1, count, closed)),
        (bg0, guide_lift(bg0, bg1, count, closed)),
    ];
    let cuts: Vec<f64> = std::iter::once(0.0)
        .chain(guide_contact_stations(&ends, n, closed)?)
        .chain(std::iter::once(1.0))
        .collect();
    // Homothety makes the length centroid affine too, so this is the constant
    // direction of every station, rather than a sampled test of a changing frame.
    let dir = (centroid(b)? - centroid(a)?)
        .unitize()
        .map_err(|_| invalid("two loft sections sit on top of each other"))?;
    for (&lo, &hi) in cuts.iter().zip(cuts.iter().skip(1)) {
        k.check_cancelled(OP)?;
        let loci =
            guides.map(|(start, delta)| polygon_guide(a, b, [start, delta], closed, [lo, hi]));
        let [Some(p), Some(q)] = loci else {
            return Err(invalid("a polygon guide's edge"));
        };
        let difference =
            |[qx, qy, qz]: [Ivl; 3], [px, py, pz]: [Ivl; 3]| [qx - px, qy - py, qz - pz];
        let ([p0, p1, p2], [q0, q1, q2]) = (p, q);
        let chord = [difference(q0, p0), difference(q1, p1), difference(q2, p2)];
        if side_planes::chord_loses_direction(k, &chord, planes, dir)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the two polygon sections differ only by a positive scale and a translation.
/// Their centroid then follows the same affine motion as their vertices.
fn homothetic_lines(a: &[(Plain, NurbCurve)], b: &[(Plain, NurbCurve)]) -> bool {
    let lines = |s: &[(Plain, NurbCurve)]| {
        s.iter()
            .all(|(p, _)| p.degree == 1 && p.points.len() == 2 && !p.is_rational())
    };
    if !lines(a) || !lines(b) {
        return false;
    }
    let Some(((p, _), (q, _))) = a.first().zip(b.first()) else {
        return false;
    };
    let ([p0, p1], [q0, q1]) = (p.points.as_slice(), q.points.as_slice()) else {
        return false;
    };
    let edge = *p1 - *p0;
    let squared = edge.dot(edge);
    if squared <= 0.0 {
        return false;
    }
    let ratio = (*q1 - *q0).dot(edge) / squared;
    // The sections' own coordinates are rounded, so equality holds only to their last digits.
    let size = b
        .iter()
        .flat_map(|(q, _)| &q.points)
        .map(|q| (*q - *q0).length())
        .fold(0.0, f64::max);
    let rounding = 1e-12 * size;
    ratio > 0.0
        && a.iter().zip(b).all(|((p, _), (q, _))| {
            p.points
                .iter()
                .zip(&q.points)
                .all(|(p, q)| ((*q - *q0) - (*p - *p0) * ratio).length() <= rounding)
        })
}

/// The quadratic Bernstein net of a guided point over one polygon edge and height interval.
/// The edge parameter and height are affine; their bilinear blend has these three blossom
/// values. Every arithmetic operation is enclosed, including the edge's lifted parameter.
fn polygon_guide(
    a: &[(Plain, NurbCurve)],
    b: &[(Plain, NurbCurve)],
    [start, delta]: [f64; 2],
    closed: bool,
    [lo, hi]: [f64; 2],
) -> Option<[[Ivl; 3]; 3]> {
    #[allow(clippy::cast_precision_loss)] // at most MAX_CURVES
    let count = a.len() as f64;
    let lifted = (start + delta * (0.5 * (lo + hi))).floor();
    // An open wire's last end belongs to its last edge; a closed one goes on at the first.
    let lifted = if closed {
        lifted
    } else {
        lifted.min(count - 1.0)
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // reduced to one lap
    let edge = lifted.rem_euclid(count) as usize;
    let (p, q) = (
        a.get(edge)?.0.points.as_slice(),
        b.get(edge)?.0.points.as_slice(),
    );
    let ([p0, p1], [q0, q1]) = (p, q) else {
        return None;
    };
    let edge_at = |p: Point3, q: Point3, f: f64| {
        let u = Ivl::from(start) + Ivl::from(delta) * Ivl::from(f) - Ivl::from(lifted);
        let lerp = |p: f64, q: f64| Ivl::from(p) + (Ivl::from(q) - Ivl::from(p)) * u;
        [lerp(p.x, q.x), lerp(p.y, q.y), lerp(p.z, q.z)]
    };
    let blend = |[px, py, pz]: [Ivl; 3], [qx, qy, qz]: [Ivl; 3], f: f64| {
        let f = Ivl::from(f);
        [px + (qx - px) * f, py + (qy - py) * f, pz + (qz - pz) * f]
    };
    let (p_lo, p_hi) = (edge_at(*p0, *p1, lo), edge_at(*p0, *p1, hi));
    let (q_lo, q_hi) = (edge_at(*q0, *q1, lo), edge_at(*q0, *q1, hi));
    let [ax, ay, az] = blend(p_lo, q_lo, hi);
    let [bx, by, bz] = blend(p_hi, q_hi, lo);
    let half = Ivl::from(0.5);
    Some([
        blend(p_lo, q_lo, lo),
        [(ax + bx) * half, (ay + by) * half, (az + bz) * half],
        blend(p_hi, q_hi, hi),
    ])
}

/// A wire of the loft: a section's curves or a station's, at loft parameter `(span, f)`, and
/// per rail the rail's parameter and point there.
pub(crate) struct Wire {
    pub(crate) span: usize,
    pub(crate) f: f64,
    pub(crate) curves: Vec<Plain>,
    pub(crate) hits: Vec<(f64, Point3)>,
}

/// The closest point of a section's curves to `pt`: wire parameter, point, and distance.
fn closest_on_section(
    k: &Kernel,
    s_curves: &[&Curve],
    curves: Option<&[(Plain, NurbCurve)]>,
    pt: Point3,
) -> Result<(f64, Point3, f64)> {
    let mut best: Option<(f64, Point3, f64)> = None;
    for (i, c) in s_curves.iter().enumerate() {
        let near = crate::query::api_queries::curve_closest_point(k, c, pt)?;
        let original = Plain::of(c)?;
        let plain = match curves {
            Some(curves) => {
                &curves
                    .get(i)
                    .ok_or_else(|| invalid("a section's curves"))?
                    .0
            }
            None => &original,
        };
        // Degree/knot compatibility can normalize the domain, and a straight piece
        // taking its partner's weights changes its parametrization. Project onto that
        // exact representation for the wire parameter; retain source distance below.
        let parameter = if original.pairs(plain) {
            near.parameter
        } else {
            crate::query::api_queries::curve_closest_point(k, &plain.curve()?, near.closest.point)?
                .parameter
        };
        let (Some(&t0), Some(&t1)) = (
            plain.knots.get(plain.degree),
            plain.knots.get(plain.points.len()),
        ) else {
            return Err(invalid("a curve's knots"));
        };
        let f = ((parameter - t0) / (t1 - t0)).clamp(0.0, 1.0);
        let d = near.closest.distance;
        if best.is_none_or(|b| d < b.2) {
            #[allow(clippy::cast_precision_loss)] // at most MAX_CURVES
            let g = i as f64 + f;
            best = Some((g, near.closest.point, d));
        }
    }
    best.ok_or_else(|| invalid("a section's curves"))
}

/// Where a rail passes closest to a 3D section's curves.
struct RailHit {
    t: f64,
    hit: Point3,
    g: f64,
    on: Point3,
    distance: f64,
}

/// Candidate parameter span on a rail curve near a 3D section.
struct SpanCand {
    a: f64,
    b: f64,
    t0: f64,
    approx_dist: f64,
}

/// Where `rail` passes closest to a 3D section's curves: rail parameter, point on rail,
/// section wire parameter, point on section, and distance.
fn anchor_rail_to_curves(
    k: &Kernel,
    rail: &Curve,
    rail_plain: &Plain,
    rail_nurb: &NurbCurve,
    s_curves: &[&Curve],
    curves: &[(Plain, NurbCurve)],
    tol: f64,
) -> Result<RailHit> {
    const SEC_SAMPLES: usize = 64;
    const RAIL_SUB: usize = 16;
    const GOLDEN: f64 = 0.618_033_988_749_894_9;

    // Sample the section curves into chords and bound them.
    let mut sec_lo = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut sec_hi = Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut polys: Vec<Vec<Point3>> = Vec::new();
    let mut max_step = 0.0_f64;
    for (plain, nurb) in curves {
        for p in &plain.points {
            sec_lo = Point3::new(sec_lo.x.min(p.x), sec_lo.y.min(p.y), sec_lo.z.min(p.z));
            sec_hi = Point3::new(sec_hi.x.max(p.x), sec_hi.y.max(p.y), sec_hi.z.max(p.z));
        }
        let mut pts = Vec::new();
        for j in 0..=SEC_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let f = j as f64 / SEC_SAMPLES as f64;
            pts.push(plain.point_at(nurb, f)?);
        }
        for w in pts.windows(2) {
            if let [p0, p1] = *w {
                max_step = max_step.max(p0.distance(p1));
            }
        }
        polys.push(pts);
    }

    let (Some(&r0), Some(&r1)) = (
        rail_plain.knots.get(rail_plain.degree),
        rail_plain.knots.get(rail_plain.points.len()),
    ) else {
        return Err(invalid("a rail's knots"));
    };
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for w in rail_plain.knots.windows(2) {
        let [k0, k1] = *w else {
            continue;
        };
        let (a, b) = (k0.max(r0), k1.min(r1));
        if b <= a {
            continue;
        }
        if rail_plain.degree <= 1 {
            spans.push((a, b));
        } else {
            for j in 0..RAIL_SUB {
                #[allow(clippy::cast_precision_loss)]
                let f0 = j as f64 / RAIL_SUB as f64;
                #[allow(clippy::cast_precision_loss)]
                let f1 = (j + 1) as f64 / RAIL_SUB as f64;
                spans.push((a + (b - a) * f0, a + (b - a) * f1));
            }
        }
    }

    let mut best: Option<RailHit> = None;
    let mut closest_span: Option<SpanCand> = None;
    let mut candidates: Vec<(f64, f64, f64)> = Vec::new();
    for (a, b) in spans {
        let pa = rail_nurb.eval(a, Side::Left)?;
        let pb = rail_nurb.eval(b, Side::Left)?;
        let sag = if rail_plain.degree <= 1 {
            0.0
        } else {
            let pm = rail_nurb.eval(0.5 * (a + b), Side::Left)?;
            2.0 * pm.distance(pa + (pb - pa) * 0.5)
        };
        let pad = tol + max_step + sag;
        let seg_lo = Point3::new(pa.x.min(pb.x), pa.y.min(pb.y), pa.z.min(pb.z));
        let seg_hi = Point3::new(pa.x.max(pb.x), pa.y.max(pb.y), pa.z.max(pb.z));
        let overlaps = seg_hi.x >= sec_lo.x - pad
            && seg_lo.x <= sec_hi.x + pad
            && seg_hi.y >= sec_lo.y - pad
            && seg_lo.y <= sec_hi.y + pad
            && seg_hi.z >= sec_lo.z - pad
            && seg_lo.z <= sec_hi.z + pad;
        if !overlaps {
            continue;
        }
        let mut approx: Option<(f64, f64)> = None;
        for poly in &polys {
            for w in poly.windows(2) {
                if let [q0, q1] = *w {
                    let hits = segment_segment_closest_point(pa, pb, q0, q1, 0.0)?;
                    let [s, _] = hits.params1;
                    let [d, _] = hits.distances;
                    if hits.count > 0 && approx.is_none_or(|(_, bd)| d < bd) {
                        approx = Some((s, d));
                    }
                }
            }
        }
        let Some((s0, d_approx)) = approx else {
            continue;
        };
        let t0 = a + (b - a) * s0;
        if closest_span
            .as_ref()
            .is_none_or(|c| d_approx < c.approx_dist)
        {
            closest_span = Some(SpanCand {
                a,
                b,
                t0,
                approx_dist: d_approx,
            });
        }
        if d_approx <= pad {
            candidates.push((a, b, t0));
        }
    }
    if candidates.is_empty() {
        if let Some(c) = closest_span {
            candidates.push((c.a, c.b, c.t0));
        } else {
            candidates.push((r0, r1, 0.5 * (r0 + r1)));
        }
    }

    for (a, b, t0) in candidates {
        let mut lo = a;
        let mut hi = b;
        let eval_dist = |t: f64| -> Result<(f64, Point3, f64)> {
            let pt = rail_nurb.eval(t, Side::Left)?;
            closest_on_section(k, s_curves, Some(curves), pt)
        };
        for _ in 0..48 {
            let x = hi - GOLDEN * (hi - lo);
            let y = lo + GOLDEN * (hi - lo);
            let dx = eval_dist(x)?.2;
            let dy = eval_dist(y)?.2;
            if dx < dy {
                hi = y;
            } else {
                lo = x;
            }
        }
        let mut t_best = 0.5 * (lo + hi);
        let mut res = eval_dist(t_best)?;
        for cand in [a, b, t0] {
            let info = eval_dist(cand)?;
            if info.2 < res.2 {
                t_best = cand;
                res = info;
            }
        }
        let hit = rail.evaluate_point(k, t_best)?;
        let (g, on, distance) = closest_on_section(k, s_curves, Some(curves), hit)?;
        if best.as_ref().is_none_or(|b| distance < b.distance) {
            best = Some(RailHit {
                t: t_best,
                hit,
                g,
                on,
                distance,
            });
        }
    }
    best.ok_or_else(|| invalid("a guide rail does not pass through every section"))
}

/// The loft through `sections` guided by `rails` (module docs).
///
/// # Errors
///
/// `InvalidInput` and `Unsupported` for the refusals the module names;
/// [`crate::error::sweep::SweepFailure::RailPastStationCap`] where the certificate is not met
/// within [`RailLoftOptions::max_wires`]; those of the crossings, projections, the skin and
/// the bound.
pub fn loft_rails(
    k: &mut Kernel,
    sections: &[RailSection<'_>],
    rails: &[&Curve],
    opts: &RailLoftOptions,
) -> Result<RailedLoft> {
    let space: Vec<SpaceRailSection<'_>> = sections
        .iter()
        .map(|s| SpaceRailSection {
            plane: Some((s.origin, s.normal)),
            curves: s.curves.clone(),
        })
        .collect();
    loft_rails_space(k, &space, rails, opts)
}

/// [`loft_rails`] through sections that may be planar or 3D curve chains in space
/// ([`SpaceRailSection`]).
///
/// # Errors
///
/// As [`loft_rails`].
pub fn loft_rails_space(
    k: &mut Kernel,
    sections: &[SpaceRailSection<'_>],
    rails: &[&Curve],
    opts: &RailLoftOptions,
) -> Result<RailedLoft> {
    k.check_cancelled(OP)?;
    let loft = Loft::new(k, sections, rails, opts)?;
    if !loft.contacts.is_empty() {
        return loft_contact_pieces(k, &loft);
    }
    let spans = sections.len() - 1;
    // the sections, with the rails' own hits
    let mut wires: Vec<Wire> = Vec::new();
    for i in 0..sections.len() {
        let curves = loft
            .sections
            .get(i)
            .ok_or_else(|| invalid("sections"))?
            .iter()
            .map(|(c, _)| c.clone())
            .collect();
        let mut hits = Vec::new();
        for anchors in &loft.anchors {
            let a = anchors.get(i).ok_or_else(|| invalid("a rail's anchors"))?;
            hits.push((a.t, a.hit));
        }
        let (span, f) = if i < spans {
            (i, 0.0)
        } else {
            (spans - 1, 1.0)
        };
        wires.push(Wire {
            span,
            f,
            curves,
            hits,
        });
    }
    skin_and_certify(
        k,
        wires,
        spans,
        rails,
        opts,
        loft.tolerance,
        &mut |k: &Kernel, i: usize, f: f64| loft.station(k, i, f),
    )
}

/// One open profile swept along two rails (module docs, "One profile along two rails"): the
/// profile's curves `profile`, end to end, its start on an end of `rails[0]` and its end on
/// an end of `rails[1]` (or the other way round; a rail drawn towards the profile is run from
/// its end), placed at stations of the rails' common
/// parameter and skinned, each rail certified within `opts.tolerance` of the skin's guided edge
/// (`skin_and_certify`). `opts.closed` and `opts.cap` must be false. The bounds are per rail,
/// in the order given.
///
/// # Errors
///
/// `InvalidInput` and `Unsupported` for the refusals the module names;
/// [`crate::error::sweep::SweepFailure::RailPastStationCap`] where the certificate is not met
/// within [`RailLoftOptions::max_wires`]; those of the evaluations, the skin and the bound.
pub fn sweep_two_rails(
    k: &mut Kernel,
    profile: &[&Curve],
    rails: [&Curve; 2],
    opts: &RailLoftOptions,
) -> Result<RailedLoft> {
    if !opts.tolerance.is_valid() {
        return Err(invalid("a sweep's tolerance is finite and positive"));
    }
    if !(1..=3).contains(&opts.degree) {
        return Err(invalid("a sweep's skin degree is 1 to 3"));
    }
    if opts.closed || opts.cap {
        return Err(unsupported(
            "a closed or capped two-rail sweep: two-rail sweeps take open profiles",
        ));
    }
    if profile.is_empty() || profile.len() > MAX_CURVES {
        return Err(invalid("a profile has 1 to 1000 curves"));
    }
    let tol = k.tolerances.zone_tol_3d;
    let mut curves = Vec::new();
    for c in profile {
        let plain = Plain::of(c)?;
        let nurb = plain.nurb()?;
        curves.push((plain, nurb));
    }
    // end to end, open
    let mut ends = Vec::new();
    for (plain, nurb) in &curves {
        ends.push((plain.point_at(nurb, 0.0)?, plain.point_at(nurb, 1.0)?));
    }
    for w in ends.windows(2) {
        if let [(_, end), (start, _)] = w {
            if end.distance(*start) > tol {
                return Err(invalid("a profile's curves do not run end to end"));
            }
        }
    }
    let (Some(&(a0, _)), Some(&(_, b0))) = (ends.first(), ends.last()) else {
        return Err(invalid("a profile has 1 to 1000 curves"));
    };
    if a0.distance(b0) <= tol {
        return Err(unsupported(
            "a closed profile: two-rail sweeps take open profiles",
        ));
    }
    // which rail leaves the profile's start, and which way each rail was drawn: a rail drawn
    // towards the profile is run from its end (#35708). The rails as drawn come first, so a
    // rail with both ends on the profile's is taken as it was before.
    let [r0, r1] = rails;
    let mut found = None;
    'drawn: for back in [[false, false], [true, false], [false, true], [true, true]] {
        let [back0, back1] = back;
        let (s0, s1) = (
            rail_at(k, Rail::new(r0, back0), 0.0)?,
            rail_at(k, Rail::new(r1, back1), 0.0)?,
        );
        for swapped in [false, true] {
            let (a, b) = if swapped { (s1, s0) } else { (s0, s1) };
            if a.1.distance(a0) <= tol && b.1.distance(b0) <= tol {
                found = Some((swapped, back, a, b));
                break 'drawn;
            }
        }
    }
    let Some((swapped, [back0, back1], a, b)) = found else {
        return Err(invalid(
            "a profile whose ends are not on the rails' ends: each rail starts or ends at an end of the profile",
        ));
    };
    let (r0, r1) = (Rail::new(r0, back0), Rail::new(r1, back1));
    let ordered: [Rail; 2] = if swapped { [r1, r0] } else { [r0, r1] };
    let mut lo = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (plain, _) in &curves {
        for q in &plain.points {
            if !(q.x.is_finite() && q.y.is_finite() && q.z.is_finite()) {
                return Err(invalid("a profile's control point is not finite"));
            }
            lo = Point3::new(lo.x.min(q.x), lo.y.min(q.y), lo.z.min(q.z));
            hi = Point3::new(hi.x.max(q.x), hi.y.max(q.y), hi.z.max(q.z));
        }
    }
    if a.2.dot(b.2) <= 0.0 {
        return Err(invalid(
            "two rails starting the opposite ways: they run from the profile's two ends the same way",
        ));
    }
    let chord = b.1 - a.1;
    let size = lo.distance(hi).max(chord.length());
    let tolerance = opts.tolerance.resolve(size);
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(invalid("a sweep's tolerance is finite and positive"));
    }
    let (across, d) = chord_frame(chord, a.2, b.2, size)?;
    let sweep = Birail {
        profile: curves.iter().map(|(p, _)| p.clone()).collect(),
        rails: ordered,
        origin: a.1,
        along: d,
        across,
        length: chord.length(),
        size,
        fit: opts.fit,
    };
    let start = Wire {
        span: 0,
        f: 0.0,
        curves: sweep.profile.clone(),
        hits: vec![(a.0, a.1), (b.0, b.1)],
    };
    let (curves1, hits1) = sweep.station(k, 1.0)?;
    let end = Wire {
        span: 0,
        f: 1.0,
        curves: curves1,
        hits: hits1,
    };
    let rail_list: Vec<&Curve> = ordered.iter().map(|r| r.curve).collect();
    let mut made = skin_and_certify(
        k,
        vec![start, end],
        1,
        &rail_list,
        opts,
        tolerance,
        &mut |k: &Kernel, _span: usize, f: f64| sweep.station(k, f),
    )?;
    if swapped {
        made.bounds.reverse();
    }
    Ok(made)
}

/// A two-rail sweep's rail: the curve, and whether the sweep runs it from its end to its start
/// (a rail drawn towards the profile).
#[derive(Clone, Copy)]
struct Rail<'a> {
    curve: &'a Curve,
    backwards: bool,
}

impl<'a> Rail<'a> {
    fn new(curve: &'a Curve, backwards: bool) -> Self {
        Self { curve, backwards }
    }
}

/// Rail `rail` at the common parameter `f` (its natural range mapped linearly onto `[0, 1]`,
/// from its end for a rail run backwards): the curve's parameter, the point and the unit
/// tangent the way the sweep travels.
fn rail_at(k: &Kernel, rail: Rail, f: f64) -> Result<(f64, Point3, Vec3)> {
    let c = rail.curve;
    let iv = c.natural_interval();
    // the curve's own fraction, and its far end evaluated from inside its range
    let g = if rail.backwards { 1.0 - f } else { f };
    let t = iv.min() + (iv.max() - iv.min()) * g;
    // at a corner inside the range, the tangent of the side the sweep travels into
    let from_left = if rail.backwards { g > 0.0 } else { g >= 1.0 };
    let d = c.evaluate(k, t, 1, from_left, true)?;
    let (Some(&q), Some(&dq)) = (d.first(), d.get(1)) else {
        return Err(invalid("a rail's derivative"));
    };
    let dq = dq
        .unitize()
        .map_err(|_| invalid("a rail with no tangent"))?;
    Ok((t, q, if rail.backwards { -dq } else { dq }))
}

/// The unit chord and the direction of travel at a station: the chord `chord` between the
/// rails' points, the mean of their unit tangents `t0`, `t1` made square to it.
fn chord_frame(chord: Vec3, t0: Vec3, t1: Vec3, size: f64) -> Result<(Vec3, Vec3)> {
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(chord.length() > 1e-6 * size.max(1e-9)) {
        return Err(invalid(
            "the two rails come together: the sweep would shrink to nothing",
        ));
    }
    let across = chord
        .unitize()
        .map_err(|_| invalid("the two rails come together"))?;
    let mean = (t0 + t1) * 0.5;
    let along = mean - across * mean.dot(across);
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(along.length() > 1e-6) {
        return Err(invalid(
            "the rails run along the line between them: the sweep has no direction",
        ));
    }
    let along = along
        .unitize()
        .map_err(|_| invalid("the rails run along the line between them"))?;
    Ok((across, along))
}

/// A two-rail sweep's construction: its profile and the frame it is drawn in at the start.
struct Birail<'a> {
    profile: Vec<Plain>,
    rails: [Rail<'a>; 2],
    /// The first rail's end on the profile, where the profile's start lies.
    origin: Point3,
    /// The direction of travel at the start.
    along: Vec3,
    /// The unit chord at the start.
    across: Vec3,
    /// The chord's length at the start.
    length: f64,
    size: f64,
    fit: RailFit,
}

impl Birail<'_> {
    /// The profile placed at the common parameter `f`, and each rail's parameter and point there.
    fn station(&self, k: &Kernel, f: f64) -> Result<StationAt> {
        let [r0, r1] = self.rails;
        let (a, b) = (rail_at(k, r0, f)?, rail_at(k, r1, f)?);
        let chord = b.1 - a.1;
        let (across, along) = chord_frame(chord, a.2, b.2, self.size)?;
        let m = rail_frame(
            self.along,
            self.across,
            along,
            across,
            chord.length() / self.length,
            self.fit,
        );
        let placed = Affine {
            from: self.origin,
            to: a.1,
            m,
        };
        let curves = self
            .profile
            .iter()
            .map(|c| c.with(c.points.iter().map(|q| placed.apply(*q)).collect()))
            .collect();
        Ok((curves, vec![(a.0, a.1), (b.0, b.1)]))
    }
}

/// The loft's skin-and-certificate loop (module docs, "Where the stations go, and the
/// certificate"): from the wires `wires` (the sections, each with its rails' crossings, `spans`
/// spans between them), a station placed by `station(k, span, f)` at each span's middle, the
/// wires skinned, each rail bounded against the skin on every span between neighbouring wires,
/// and a span whose bound is above the tolerance given a station at its middle, until every
/// span is certified; past [`RailLoftOptions::max_wires`] refused, naming the bound reached.
///
/// # Errors
///
/// [`crate::error::sweep::SweepFailure::RailPastStationCap`] past the wire cap; those of
/// `station`, the skin and the bound.
fn skin_and_certify(
    k: &mut Kernel,
    mut wires: Vec<Wire>,
    spans: usize,
    rails: &[&Curve],
    opts: &RailLoftOptions,
    tolerance: f64,
    station: &mut dyn FnMut(&Kernel, usize, f64) -> Result<StationAt>,
) -> Result<RailedLoft> {
    // one station at each span's middle
    let mut pending: Vec<(usize, f64)> = (0..spans).map(|i| (i, 0.5)).collect();
    // the largest bound the last skin proved (none before the first)
    let mut reached = f64::INFINITY;
    loop {
        if wires.len() + pending.len() > opts.max_wires {
            return Err(crate::error::Failure::new(
                OP,
                crate::error::sweep::SweepFailure::RailPastStationCap {
                    asked: tolerance,
                    reached,
                    wires: wires.len(),
                },
            )
            .into_error());
        }
        for (i, f) in pending.drain(..) {
            let (curves, hits) = station(&*k, i, f)?;
            wires.push(Wire {
                span: i,
                f,
                curves,
                hits,
            });
        }
        wires.sort_by(|a, b| a.span.cmp(&b.span).then(a.f.total_cmp(&b.f)));
        let skin = skin_of(k, &wires, rails.len(), opts)?;
        let (bounds, failing) = certify(k, &skin, &wires, rails, tolerance)?;
        reached = bounds.iter().copied().fold(0.0_f64, |worst, bound| {
            if bound.is_finite() {
                worst.max(bound)
            } else {
                f64::INFINITY
            }
        });
        if failing.is_empty() {
            return Ok(RailedLoft {
                skin,
                wires: wires.len(),
                bounds,
            });
        }
        for j in failing {
            let (Some(a), Some(b)) = (wires.get(j), wires.get(j + 1)) else {
                continue;
            };
            // the middle of the two wires' loft parameters: within one span (a section ends
            // a span at f 1 and starts the next at f 0)
            let (span, f) = if a.span == b.span {
                (a.span, 0.5 * (a.f + b.f))
            } else {
                (a.span, 0.5 * (a.f + 1.0))
            };
            pending.push((span, f));
        }
    }
}

/// The skin through the wires, which guide `rails` rails. Warped wires (three or more rails)
/// come started alike, so each keeps its start: moved to the start nearest the wire before, as the
/// skin moves a planar wire whose plane turns, the walls would twist off the rails. One or two
/// rails, and [`RailLoftOptions::leaning_warp`], keep the skin they had. Its ends are as `opts`
/// says.
fn skin_of(
    k: &mut Kernel,
    wires: &[Wire],
    rails: usize,
    opts: &RailLoftOptions,
) -> Result<SkinPrimitive> {
    let curves: Vec<&[Plain]> = wires.iter().map(|w| w.curves.as_slice()).collect();
    let starts = if rails >= 3 && !opts.leaning_warp {
        SkinStarts::MATCHED
    } else {
        SkinStarts::default()
    };
    let starts = SkinStarts {
        homogeneous_spacing: opts.homogeneous_spacing,
        ..starts
    };
    skin_through(k, &curves, opts.degree, opts.cap, opts.ends, starts)
}

/// The skin through wires of plain curves, in order, of `degree` across them, capped or not;
/// with an end not free, the skin with those ends ([`create_skin_primitive_with_ends`]).
fn skin_through(
    k: &mut Kernel,
    wires: &[&[Plain]],
    degree: usize,
    cap: bool,
    ends: [SkinEnd; 2],
    starts: SkinStarts,
) -> Result<SkinPrimitive> {
    let (counts, curves) = wire_curves(wires)?;
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_skin_primitive_with_ends(k, &counts, &refs, degree, cap, ends, starts)
}

/// [`skin_through`], the same skin bit for bit, and the columns of the wires each of its side
/// faces runs along, as the skin's construction traces them.
fn skin_through_traced(
    k: &mut Kernel,
    wires: &[&[Plain]],
    degree: usize,
    cap: bool,
    ends: [SkinEnd; 2],
    starts: SkinStarts,
) -> Result<(SkinPrimitive, SideColumns)> {
    let (counts, curves) = wire_curves(wires)?;
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let (skin, sources) =
        create_skin_primitive_with_sources_and_ends(k, &counts, &refs, degree, cap, ends, starts)?;
    // The sources number the curves on through all the wires, so with as many in each a curve's
    // column is what is left of its number after the wires before it.
    let row = counts
        .first()
        .copied()
        .filter(|n| counts.iter().all(|c| c == n));
    let (SkinSources::Traced(faces), Some(row)) = (sources, row) else {
        return Ok((skin, None));
    };
    let columns = faces
        .into_iter()
        .map(|(face, swept)| {
            let mut columns: Vec<usize> = swept
                .into_iter()
                .filter_map(|curve| curve.checked_rem(row))
                .collect();
            columns.sort_unstable();
            columns.dedup();
            (face, columns)
        })
        .collect();
    Ok((skin, Some(columns)))
}

/// How many curves each wire has, and all their curves, wire by wire.
fn wire_curves(wires: &[&[Plain]]) -> Result<(Vec<usize>, Vec<Curve>)> {
    let mut curves = Vec::new();
    let mut counts = Vec::new();
    for w in wires {
        counts.push(w.len());
        for c in *w {
            curves.push(c.curve()?);
        }
    }
    Ok((counts, curves))
}

/// Skin a bounded turn on each smooth contact interval. Refinement stays inside those
/// intervals: neither a cubic nor a rail certificate may bridge a section corner.
fn loft_contact_pieces(k: &mut Kernel, loft: &Loft<'_>) -> Result<RailedLoft> {
    let cuts: Vec<f64> = std::iter::once(0.0)
        .chain(loft.contacts.iter().copied())
        .chain(std::iter::once(1.0))
        .collect();
    let mut skins = Vec::new();
    let mut wires = 0usize;
    let mut bounds = vec![0.0_f64; loft.rails.len()];
    for (&lo, &hi) in cuts.iter().zip(cuts.iter().skip(1)) {
        k.check_cancelled(OP)?;
        let mut opts = *loft.opts;
        // Shared event wires count only once against the original global cap.
        opts.max_wires = opts.max_wires.saturating_sub(wires.saturating_sub(1));
        opts.ends = [
            if lo == 0.0 {
                opts.ends[0]
            } else {
                SkinEnd::Free
            },
            if hi == 1.0 {
                opts.ends[1]
            } else {
                SkinEnd::Free
            },
        ];
        let at = |k: &Kernel, f: f64| -> Result<StationAt> {
            if f == 0.0 || f == 1.0 {
                let i = usize::from(f == 1.0);
                let curves = loft.sections.get(i).ok_or_else(|| invalid("sections"))?;
                let hits = loft
                    .anchors
                    .iter()
                    .map(|a| {
                        let a = a.get(i).ok_or_else(|| invalid("a rail's anchors"))?;
                        Ok((a.t, a.hit))
                    })
                    .collect::<Result<Vec<_>>>()?;
                return Ok((curves.iter().map(|(p, _)| p.clone()).collect(), hits));
            }
            loft.station(k, 0, f)
        };
        let mut ends = Vec::new();
        for (f, global) in [(0.0, lo), (1.0, hi)] {
            let (curves, hits) = at(k, global)?;
            ends.push(Wire {
                span: 0,
                f,
                curves,
                hits,
            });
        }
        let made = skin_and_certify(
            k,
            ends,
            1,
            loft.rails,
            &opts,
            loft.tolerance,
            &mut |k, _, f| at(k, lo + (hi - lo) * f),
        )?;
        wires += made.wires - usize::from(!skins.is_empty());
        for (bound, here) in bounds.iter_mut().zip(made.bounds) {
            *bound = bound.max(here);
        }
        skins.push((made.skin, None));
    }
    let (skin, _) = join_contact_skins(k, skins)?;
    Ok(RailedLoft {
        skin,
        wires,
        bounds,
    })
}

/// Skin already placed rail stations, splitting at the interior row indices `contacts`.
/// Each piece interpolates the common contact row, with independent one-sided tangents.
/// Only the first and last pieces retain their caps and end conditions. This is also the
/// station-building adapter's skin; no rail certificate is implied by this entry point.
/// With the skin, the columns of `rows` each side face runs along, on every piece: a wall
/// between two contacts reaches neither end row, so nothing there says what it comes from.
///
/// # Errors
/// `InvalidInput` for contact indices out of order or outside the interior rows; those of
/// the section curves, the skin, and stitching the identical contact curves.
pub fn skin_rail_stations(
    k: &mut Kernel,
    rows: &[Vec<SectionCurve>],
    contacts: &[usize],
    opts: &RailLoftOptions,
) -> Result<StationSkin> {
    let plains = rows
        .iter()
        .map(|row| row.iter().map(plain_of).collect::<Result<Vec<_>>>())
        .collect::<Result<Vec<_>>>()?;
    let last = rows
        .len()
        .checked_sub(1)
        .ok_or_else(|| invalid("sections"))?;
    let mut skins = Vec::new();
    let mut start = 0usize;
    for end in contacts.iter().copied().chain(std::iter::once(last)) {
        if end <= start || end > last || (end == last && skins.len() < contacts.len()) {
            return Err(invalid("contact stations must be ordered interior rows"));
        }
        k.check_cancelled(OP)?;
        let piece = plains.get(start..=end).ok_or_else(|| invalid("sections"))?;
        let curves: Vec<&[Plain]> = piece.iter().map(Vec::as_slice).collect();
        let ends = [
            if start == 0 {
                opts.ends[0]
            } else {
                SkinEnd::Free
            },
            if end == last {
                opts.ends[1]
            } else {
                SkinEnd::Free
            },
        ];
        skins.push(skin_through_traced(
            k,
            &curves,
            opts.degree,
            opts.cap,
            ends,
            SkinStarts {
                homogeneous_spacing: opts.homogeneous_spacing,
                ..SkinStarts::default()
            },
        )?);
        start = end;
    }
    let (skin, columns) = join_contact_skins(k, skins)?;
    Ok(StationSkin { skin, columns })
}

/// Delete a contact piece's start caps and its end caps, each where asked: another piece goes on
/// there.
fn delete_caps(k: &mut Kernel, skin: &mut SkinPrimitive, start: bool, end: bool) -> Result<()> {
    use crate::topology::brep::p3::{delete_face, edit_brep, DeleteFaceOptions};

    let starts = skin.start_faces.iter().filter(|_| start);
    let discard: Vec<_> = starts
        .chain(skin.end_faces.iter().filter(|_| end))
        .copied()
        .collect();
    for face in discard {
        edit_brep(k, &mut skin.brep, |k, b, scope| {
            delete_face(
                k,
                b,
                scope.env,
                &mut scope.marks,
                face,
                DeleteFaceOptions::default(),
            )?;
            Ok(())
        })?;
    }
    if start {
        skin.start_faces.clear();
    }
    if end {
        skin.end_faces.clear();
    }
    Ok(())
}

/// Join contact pieces along their identical boundary curves, without interior caps.
/// Keep the face maps for the rail certificate and the callers' cap and wall naming: the first
/// piece's faces stay themselves, and a later piece's are followed to their copies. The stitch
/// renumbers none (it glues edges and turns faces over in place, and without the removal of
/// slivers it deletes no face). The columns are known only where every piece's are.
fn join_contact_skins(
    k: &mut Kernel,
    skins: Vec<(SkinPrimitive, SideColumns)>,
) -> Result<(SkinPrimitive, SideColumns)> {
    use crate::topology::brep::p3::{
        merge_brep, notify_serial, topology_ref, with_kernel_callbacks,
    };
    use crate::topology::brep::p5::stitch_and_orient_exact_sweep_with;
    use crate::topology::proto_topology::p1::CopyBrepMap;
    use solidcore_kernel::EntityRef;

    let count = skins.len();
    let mut joined: Option<(SkinPrimitive, SideColumns)> = None;
    for (i, (mut skin, columns)) in skins.into_iter().enumerate() {
        k.check_cancelled(OP)?;
        delete_caps(k, &mut skin, i > 0, i + 1 < count)?;
        if let Some((all, along)) = &mut joined {
            let serial = notify_serial(&mut k.context, &mut skin.brep)?;
            let source_key = move |e| topology_ref(serial, e);
            let mut copies = CopyBrepMap::new();
            with_kernel_callbacks(k, &mut all.brep, |k, b, env| {
                merge_brep(
                    k,
                    env,
                    b,
                    &skin.brep,
                    &source_key,
                    None,
                    Some(&mut copies),
                    false,
                )
            })?;
            let face_copy = |f| match copies.get_at(Some(EntityRef::Face(f)))? {
                Some(EntityRef::Face(f)) => Ok(f),
                _ => Err(invalid("a contact skin's copied face")),
            };
            all.side_faces.extend(
                skin.side_faces
                    .into_iter()
                    .map(face_copy)
                    .collect::<Result<Vec<_>>>()?,
            );
            all.end_faces.extend(
                skin.end_faces
                    .into_iter()
                    .map(face_copy)
                    .collect::<Result<Vec<_>>>()?,
            );
            *along = match (along.take(), columns) {
                (Some(mut along), Some(columns)) => {
                    for (f, columns) in columns {
                        along.push((face_copy(f)?, columns));
                    }
                    Some(along)
                }
                _ => None,
            };
        } else {
            joined = Some((skin, columns));
        }
    }
    let (mut joined, columns) = joined.ok_or_else(|| invalid("no contact skin pieces"))?;
    if count > 1 {
        let tolerance = joined.brep.tolerance();
        stitch_and_orient_exact_sweep_with(
            k,
            &mut joined.brep,
            None,
            Some(tolerance),
            false,
            false,
        )?;
        joined.brep.refresh_cached_topology();
    }
    Ok((joined, columns))
}

/// Per rail the largest bound between it and the skin over all spans between neighbouring
/// wires, and the spans (by their first wire) whose bound is above `tol`.
fn certify(
    k: &Kernel,
    skin: &SkinPrimitive,
    wires: &[Wire],
    rails: &[&Curve],
    tol: f64,
) -> Result<(Vec<f64>, Vec<usize>)> {
    let mut bounds = Vec::new();
    let mut failing: Vec<usize> = Vec::new();
    let surfaces: Vec<&crate::surface::surface::Surface> = skin
        .side_faces
        .iter()
        .filter_map(|&f| {
            skin.brep
                .face(f)
                .ok()
                .and_then(|face| face.surface.as_ref())
        })
        .collect();
    // each surface's Bézier patches, decomposed on its first span and kept for every span and
    // rail after it (#25084: decomposing the whole skin for each span cost more than the bounds)
    let mut patches: Vec<Option<BezierPatches>> = vec![None; surfaces.len()];
    for (r, rail) in rails.iter().enumerate() {
        let nurb = Plain::of(rail)?.nurb()?;
        // each wire's rail point found on every skin surface: (surface, parameters, distance)
        let mut feet: Vec<Vec<Option<(Point2, f64)>>> = Vec::with_capacity(wires.len());
        let mut hits = Vec::with_capacity(wires.len());
        for w in wires {
            let (t, q) = *w
                .hits
                .get(r)
                .ok_or_else(|| invalid("a wire's rail crossing"))?;
            feet.push(
                surfaces
                    .iter()
                    .map(|s| certificate::node_on(k, s, q).ok())
                    .collect(),
            );
            hits.push((t, q));
        }
        let mut worst = 0.0_f64;
        for j in 0..wires.len().saturating_sub(1) {
            let (Some(&(ta, qa)), Some(&(tb, _)), Some(fa), Some(fb)) =
                (hits.get(j), hits.get(j + 1), feet.get(j), feet.get(j + 1))
            else {
                continue;
            };
            // the span's surfaces: every one both ends lie on, each of which must hold the
            // rail (a rail along an edge between two faces lies on both; a flat wall's plane
            // runs past its face, so the bound on it alone says nothing of the edge), or,
            // with none, the one both ends lie nearest at once
            let both: Vec<(usize, Point2, Point2, f64)> = fa
                .iter()
                .zip(fb)
                .enumerate()
                .filter_map(|(si, (a, b))| {
                    let ((uva, da), (uvb, db)) = (a.as_ref()?, b.as_ref()?);
                    Some((si, *uva, *uvb, da.max(*db)))
                })
                .collect();
            let nearest = both
                .iter()
                .copied()
                .min_by(|p, q| p.3.total_cmp(&q.3))
                .ok_or_else(|| unsupported("a rail point with no foot on the loft"))?;
            let on: Vec<_> = both.iter().copied().filter(|p| p.3 <= tol).collect();
            let on = if on.is_empty() { vec![nearest] } else { on };
            let mut bound = 0.0_f64;
            for (si, uva, uvb, _) in on {
                let surf = surfaces.get(si).ok_or_else(|| invalid("a skin surface"))?;
                let slot = patches
                    .get_mut(si)
                    .ok_or_else(|| invalid("a skin surface"))?;
                if slot.is_none() {
                    *slot = Some(BezierPatches::of(k, surf)?);
                }
                let patches = slot
                    .as_ref()
                    .ok_or_else(|| invalid("a skin surface's patches"))?;
                let spans = certificate::RailSpans::about(&nurb, qa)?;
                let here = certificate::span_bound(
                    k,
                    surf,
                    patches,
                    rail,
                    &spans,
                    qa,
                    certificate::Node { t: ta, uv: uva },
                    certificate::Node { t: tb, uv: uvb },
                    tol,
                )?;
                bound = if here.is_finite() {
                    bound.max(here)
                } else {
                    f64::INFINITY
                };
            }
            worst = worst.max(bound);
            if bound > tol && !failing.contains(&j) {
                failing.push(j);
            }
        }
        bounds.push(worst);
    }
    failing.sort_unstable();
    Ok((bounds, failing))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wire of the three sides (0,-1) (1,-1) (1,1) (-1,1/2). A guide that stays on its last
    /// end, wire parameter 3, is at (-1,1/2) where the wire is open. The same parameter of a
    /// closed wire of three curves is its first point again.
    #[test]
    fn a_guide_on_the_last_end_of_an_open_wire_stays_there() {
        let corners = [[0.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 0.5]];
        let wire: Vec<_> = corners
            .iter()
            .zip(corners.iter().skip(1))
            .map(|(p, q)| {
                let points = vec![[p[0], p[1], 0.0, 1.0], [q[0], q[1], 0.0, 1.0]];
                let plain = plain_of(&SectionCurve {
                    degree: 1,
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points,
                })
                .unwrap();
                let nurb = plain.nurb().unwrap();
                (plain, nurb)
            })
            .collect();
        for (closed, [x, y]) in [(false, [-1.0, 0.5]), (true, [0.0, -1.0])] {
            let net = polygon_guide(&wire, &wire, [3.0, 0.0], closed, [0.0, 1.0]).unwrap();
            for [gx, gy, _] in net {
                assert!((gx.mid() - x).abs() < 1e-12, "closed {closed}: {gx:?}");
                assert!((gy.mid() - y).abs() < 1e-12, "closed {closed}: {gy:?}");
            }
        }
    }

    /// The moving contact crosses vertices 1 and 0 on its shorter lift, at 7/88 and
    /// 57/88. Reversing the loft complements the fractions; swapping guides or
    /// shifting the wire seam preserves the events. Fixed contacts need no split.
    #[test]
    fn contact_events_follow_the_guides_through_the_seam_in_either_direction() {
        let events = |ends: &[[f64; 2]]| guide_contact_stations(ends, 4, true).unwrap();
        let want = [7.0 / 88.0, 57.0 / 88.0];
        for ends in [
            [[1.14, 3.38], [2.74, 2.55]],
            [[2.74, 2.55], [1.14, 3.38]],
            [[2.14, 0.38], [3.74, 3.55]],
        ] {
            let found = events(&ends);
            assert_eq!(found.len(), want.len());
            for (got, want) in found.iter().zip(want) {
                assert!((got - want).abs() < 1e-14, "{found:?}");
            }
        }
        let reversed = events(&[[3.38, 1.14], [2.55, 2.74]]);
        assert_eq!(reversed.len(), want.len());
        for (got, want) in reversed.iter().zip(want.into_iter().rev().map(|f| 1.0 - f)) {
            assert!((got - want).abs() < 1e-14, "{reversed:?}");
        }
        assert!(events(&[[1.14, 1.14], [2.74, 2.74]]).is_empty());
        // A contact at an end already is a section: do not duplicate it.
        assert!(events(&[[0.0, 1.0], [2.0, 2.0]]).is_empty());
    }

    /// Wire parameters 0.92 to 2.2 and 2.92 to 4.2, which is 0.2 after the seam, both reach a
    /// corner after 0.08 of 1.28, at 1/16 of the height, and the next after 1.08, at 27/32.
    /// Rounding puts the two divisions on either side of 1/16: still one event each.
    #[test]
    fn two_guides_at_a_corner_together_make_one_contact_event() {
        let found = guide_contact_stations(&[[0.92, 2.2], [2.92, 0.2]], 4, true).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!((found[0] - 1.0 / 16.0).abs() < 1e-14, "{found:?}");
        assert!((found[1] - 27.0 / 32.0).abs() < 1e-14, "{found:?}");
    }

    /// Seven even stations are 1/8 apart. A contact a rounding below 1/8 takes that station's
    /// place, and so does one 0.001 above 1/2, less than a hundredth of the step. One at 0.7,
    /// 0.05 from the nearest, stands beside them all.
    #[test]
    fn a_contact_takes_the_place_of_the_even_station_it_falls_on() {
        let even: Vec<f64> = (1..8).map(|i| f64::from(i) / 8.0).collect();
        let below = 0.125 - 4e-17;
        assert!(below < 0.125);
        let (all, places) = stations_with_contacts(&even, &[below, 0.501, 0.7]);
        assert_eq!(all, [below, 0.25, 0.375, 0.501, 0.625, 0.7, 0.75, 0.875]);
        assert_eq!(places, [0, 3, 5]);
        assert_eq!(stations_with_contacts(&even, &[]), (even, Vec::new()));
    }

    #[test]
    fn a_kept_direction_is_decided_over_the_height_not_at_stations() {
        // The report at one tenth size, so the input box has volume 16,000 mm³.
        // In the turned construction the area is 4 h² |r|²/|a|²: the square's
        // area times the similarity's determinant. No fitted body supplies the oracle.
        for (name, end) in [
            ("crossing", Point3::new(-1.44, -6.0, 40.0)),
            ("close without crossing", Point3::new(6.0, -0.5994, 40.0)),
            ("level at the end", Point3::new(6.0, -0.6, 40.0)),
        ] {
            let k = Kernel::default();
            let square = |h, z| {
                let points = [
                    Point3::new(h, -h, z),
                    Point3::new(h, h, z),
                    Point3::new(-h, h, z),
                    Point3::new(-h, -h, z),
                ];
                points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .map(|(&a, &b)| line_curve(a, b))
                    .collect::<Vec<_>>()
            };
            let (a, b) = (square(10.0, 0.0), square(6.0, 40.0));
            let sources = [
                SpaceRailSection {
                    plane: Some((Point3::ZERO, Vec3::Z)),
                    curves: a.iter().collect(),
                },
                SpaceRailSection {
                    plane: Some((Point3::new(0.0, 0.0, 40.0), Vec3::Z)),
                    curves: b.iter().collect(),
                },
            ];
            let moving = line_curve(Point3::new(7.2, 10.0, 0.0), end);
            let kept = line_curve(Point3::new(-10.0, -4.8, 0.0), Point3::new(-6.0, -0.6, 40.0));
            let rails = [&moving, &kept];
            let opts = RailLoftOptions {
                closed: true,
                cap: true,
                ..RailLoftOptions::new(1e-6)
            };
            let loft =
                Loft::new(&k, &sources, &rails, &opts).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert!(
                loft.planes.is_empty(),
                "{name}: a station-local kept map survived"
            );
            for f in [0.2, 0.45, 0.7, 0.999] {
                let guided = loft
                    .guided(&k, 0, f)
                    .unwrap_or_else(|e| panic!("{name}, f={f}: {e:?}"));
                let [(g0, r0), (g1, r1)] = guided.pairs.as_slice() else {
                    panic!("{name}: two guides required");
                };
                let a = *g1 - *g0;
                let r = *r1 - *r0;
                let h = 10.0 - 4.0 * f;
                let want = 4.0 * h * h * r.dot(r) / a.dot(a);
                let (station, _) = loft
                    .station(&k, 0, f)
                    .unwrap_or_else(|e| panic!("{name}, f={f}: station: {e:?}"));
                let points: Vec<_> = station.iter().map(|c| c.points[0]).collect();
                let twice_area: f64 = points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .map(|(a, b)| a.x * b.y - a.y * b.x)
                    .sum();
                assert!(
                    (0.5 * twice_area.abs() - want).abs() < 1e-9,
                    "{name}, f={f}: area {} vs {want}",
                    0.5 * twice_area.abs()
                );
                assert!(
                    points.iter().all(|p| (p.z - 40.0 * f).abs() < 1e-10),
                    "{name}, f={f}: station tipped out of its plane"
                );
            }
        }
    }

    #[test]
    fn scale_rail_passing_is_decided_over_the_whole_span() {
        let pass =
            |ends, curves, closed| -> Vec<f64> { scale_rails_pass(ends, curves, closed).unwrap() };
        let at = |found: Vec<f64>, want: f64| {
            assert!(
                matches!(found.as_slice(), [f] if (f - want).abs() < 1e-14),
                "{found:?} vs {want}"
            );
        };
        for closed in [false, true] {
            // Square: g_a = 1.5 f, g_b = 1. They meet at f = 2/3, off a dyadic grid.
            at(pass([[0.0, 1.5], [1.0, 1.0]], 4, closed), 2.0 / 3.0);
            at(pass([[1.0, 1.0], [0.0, 1.5]], 4, closed), 2.0 / 3.0);
            // g_a = f and g_b = 0.5 - 0.25 f meet at f = 0.4.
            at(pass([[0.0, 1.0], [0.5, 0.25]], 4, closed), 0.4);
            // An arbitrarily small positive gap is not passing. No length/scale cutoff.
            let before = 1.0 - f64::EPSILON;
            assert!(pass([[0.0, before], [1.0, 1.0]], 4, closed).is_empty());
            // Both points really travel a quarter of the square, keeping their order.
            assert!(pass([[0.0, 1.0], [1.0, 2.0]], 4, closed).is_empty());
        }
        // A single rational circle has one wire parameter range, not four edges: 0.3 f = 0.25.
        at(pass([[0.0, 0.3], [0.25, 0.25]], 1, true), 5.0 / 6.0);
        // A crossing through the closed wire's seam: the unwrapped ends exchange order, one a
        // lap behind the other halfway up.
        at(pass([[3.5, 0.5], [0.5, 3.5]], 4, true), 0.5);
        // Both cross the seam together, keeping a positive gap.
        assert!(pass([[3.5, 0.5], [3.75, 0.75]], 4, true).is_empty());
        // The positive gap survives even when adding a lap in doubles would lose it.
        assert!(pass([[3.5, 0.0], [3.75, 1e-20]], 4, true).is_empty());
        assert!(scale_rails_pass([[0.0, f64::NAN], [1.0, 1.0]], 4, true).is_err());
        assert!(scale_rails_pass([[0.0, 0.0], [1.0, 1.0]], 0, true).is_err());
    }

    #[test]
    fn a_quarter_turn_similarity_keeps_its_map() {
        assert!(scale_rails_pass([[0.0, 0.0], [1.0, 1.0]], 4, true)
            .unwrap()
            .is_empty());
        let pairs = [(Point3::ZERO, Point3::ZERO), (Vec3::X, Vec3::Y)];
        let map = station_map(&pairs, &[], Point3::ZERO, Vec3::Z, RailFit::Scale, 1.0).unwrap();
        // Multiplication by i: (x, y, z) -> (-y, x, z), exactly a quarter turn.
        let p = Point3::new(2.0, 3.0, 4.0);
        assert!((map.apply(p) - Point3::new(-3.0, 2.0, 4.0)).length() < 1e-14);
    }

    #[test]
    fn a_relative_tolerance_is_its_fraction_of_the_size_at_least_the_floor() {
        assert!((Tolerance::Relative(1e-4).resolve(40.0) - 4e-3).abs() < 1e-15);
        assert_eq!(
            Tolerance::Relative(1e-4).resolve(1e-3),
            RELATIVE_TOLERANCE_FLOOR
        );
        assert_eq!(Tolerance::Absolute(0.5).resolve(1e6), 0.5);
        assert!(!Tolerance::Relative(f64::NAN).is_valid());
        assert!(!Tolerance::Absolute(0.0).is_valid());
    }

    #[test]
    fn a_polyline_keeps_its_points_in_order_as_a_degree_one_curve() {
        let pts = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
        ];
        let c = polyline(&pts).unwrap();
        let plain = Plain::of(&c).unwrap();
        assert_eq!(plain.degree, 1);
        assert_eq!(plain.points, pts);
        assert_eq!(plain.knots.len(), pts.len() + 2);
        assert!(plain.weights.is_none());
        assert!(polyline(&pts[..1]).is_err());
    }

    /// The arc of half angle `b` from (2, 0, z) over the y axis to (-2, 0, z), as `spans` rational
    /// quadratics.
    fn arc_over_a_chord(b: f64, spans: usize, z: f64) -> Curve {
        let r = 2.0 / det::sin(b);
        let half = b / spans as f64;
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for i in 0..=2 * spans {
            let angle = b - half * i as f64;
            let w = if i % 2 == 0 { 1.0 } else { det::cos(half) };
            let (x, y) = (r / w * det::sin(angle), r / w * det::cos(angle));
            points.push(Point3::new(x, y - r * det::cos(b), z));
            weights.push(w);
        }
        let mut knots = vec![0.0];
        for i in 0..=spans {
            knots.extend([i as f64 / spans as f64; 2]);
        }
        knots.push(1.0);
        Plain {
            degree: 2,
            knots,
            points,
            weights: Some(weights),
        }
        .curve()
        .unwrap()
    }

    /// Eight arcs of eight denominators are put over their product, of degree 16; a ninth would
    /// take it to 18, so each keeps its own. Either way every arc stays the curve it was, at the
    /// same parameters.
    ///
    /// The arcs are of one, two and three spans, so the stations between nine have joints that are
    /// inside some of the sections' arcs and between two spans of others. Every station is tangent
    /// to itself at the joints, as every arc is (with the arcs' drawn weights it would bend there
    /// by up to 0.004 radians), and ends on the straight lines through the sections' ends, with
    /// the weight 1.
    #[test]
    fn nine_arcs_keep_their_own_weights_and_their_stations_stay_smooth() {
        let arcs: Vec<Curve> = (0..9)
            .map(|i| arc_over_a_chord(0.5 + 0.2 * i as f64, 1 + i / 3, 5.0 * i as f64))
            .collect();
        let paired = |n: usize| {
            let curves: Vec<Vec<&Curve>> = arcs.iter().take(n).map(|c| vec![c]).collect();
            let given: Vec<&[&Curve]> = curves.iter().map(Vec::as_slice).collect();
            paired_sections(&given, "unpaired", Ok(())).unwrap()
        };
        let (eight, nine) = (paired(8), paired(9));
        assert!(eight.iter().all(|s| s[0].0.pairs(&eight[0][0].0)));
        assert!(nine.iter().any(|s| !s[0].0.pairs(&nine[0][0].0)));
        for (sections, degree) in [(&eight, 16), (&nine, 5)] {
            for (section, arc) in sections.iter().zip(&arcs) {
                let (plain, nurb) = &section[0];
                assert_eq!(plain.degree, degree);
                let drawn = Plain::of(arc).unwrap().nurb().unwrap();
                for i in 0..=24 {
                    let t = f64::from(i) / 24.0;
                    let was = drawn.eval(t, Side::Left).unwrap();
                    let off = nurb.eval(t, Side::Left).unwrap().distance(was);
                    assert!(off < 1e-12, "degree {degree}, t = {t}: {off}");
                }
            }
        }

        let along: Vec<f64> = (0..9).map(|i| f64::from(i) / 8.0).collect();
        let across = across_curves(&nine, &along).unwrap();
        for i in 0..=80 {
            let v = f64::from(i) / 80.0;
            let station = blend(&nine, &across, v).unwrap();
            let (plain, nurb) = &station[0];
            for (t, x) in [(0.0, 2.0), (1.0, -2.0)] {
                let end = nurb.eval(t, Side::Left).unwrap();
                assert!(end.distance(Point3::new(x, 0.0, 40.0 * v)) < 1e-11);
            }
            let weights = plain.weights.as_ref().unwrap();
            for w in [weights.first(), weights.last()] {
                assert!((w.unwrap() - 1.0).abs() < 1e-13, "v = {v}: {w:?}");
            }
            for joint in [1.0 / 3.0, 0.5, 2.0 / 3.0] {
                let (_, before) = nurb.eval_tangent(joint, Side::Right).unwrap();
                let (_, after) = nurb.eval_tangent(joint, Side::Left).unwrap();
                let sine = before.cross(after).length();
                assert!(
                    sine < 1e-10 && before.dot(after) > 0.0,
                    "v = {v}, t = {joint}: {sine}"
                );
            }
        }
    }

    /// Two curves of degree 9 and of different weights have a product of degree 18 too. Between
    /// them the loft goes straight, from the first curve as it was drawn to the second. They were
    /// drawn with weights of 1.5 and 3 at one end; both get 1 there, as at the other.
    #[test]
    fn two_curves_of_their_own_weights_are_blended_from_one_to_the_other() {
        let curve = |rise: f64, z: f64| {
            let at = |i: i32| f64::from(i) / 9.0;
            Plain {
                degree: 9,
                knots: [[0.0; 10], [1.0; 10]].concat(),
                points: (0..10)
                    .map(|i| Point3::new(at(i), rise * at(i) * (1.0 - at(i)), z))
                    .collect(),
                weights: Some((0..10).map(|i| 1.0 + rise * at(i)).collect()),
            }
            .curve()
            .unwrap()
        };
        let ends = [curve(0.5, 0.0), curve(2.0, 10.0)];
        let given: [&[&Curve]; 2] = [&[&ends[0]], &[&ends[1]]];
        let sections = paired_sections(&given, "unpaired", Ok(())).unwrap();
        for section in &sections {
            let weights = section[0].0.weights.as_ref().unwrap();
            for w in [weights.first(), weights.last()] {
                assert!((w.unwrap() - 1.0).abs() < 1e-14, "{w:?}");
            }
        }
        for (v, end) in [(0.0, &ends[0]), (1.0, &ends[1])] {
            let station = blend(&sections, &[], v).unwrap();
            let drawn = Plain::of(end).unwrap().nurb().unwrap();
            for i in 0..=8 {
                let t = f64::from(i) / 8.0;
                let was = drawn.eval(t, Side::Left).unwrap();
                let off = station[0].1.eval(t, Side::Left).unwrap().distance(was);
                assert!(off < 1e-12, "v = {v}, t = {t}: {off}");
            }
        }
    }

    /// The square of half side 10 at z = 0 as four lines, each from corner `i` to corner `i + 1`.
    fn square_lines() -> Vec<SectionCurve> {
        let c = [(10.0, 10.0), (-10.0, 10.0), (-10.0, -10.0), (10.0, -10.0)];
        (0..4)
            .map(|i| {
                let (a, b) = (c[i], c[(i + 1) % 4]);
                SectionCurve {
                    degree: 1,
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![[a.0, a.1, 0.0, 1.0], [b.0, b.1, 0.0, 1.0]],
                }
            })
            .collect()
    }

    /// Refinement must not insert a second interior knot into a degree-one follower
    /// whose existing knot differs from the leader's within the pairing tolerance.
    #[test]
    fn refined_near_knots_stay_valid_in_every_curve() {
        let section = |knot, z| SectionCurve {
            degree: 1,
            knots: vec![0.0, 0.0, knot, 1.0, 1.0],
            points: vec![
                [10.0, 0.0, z, 1.0],
                [0.0, 10.0, z, 1.0],
                [-10.0, 0.0, z, 1.0],
            ],
        };
        // Exercise both column orders: the decision must consider the follower too.
        for knots in [[0.5 + 1e-10, 0.5], [0.5, 0.5 + 1e-10]] {
            let columns = vec![vec![section(knots[0], 0.0), section(knots[1], 20.0)]];
            let refined = refine_for_rails(&columns, 3).unwrap();
            let column = &refined[0];
            for c in column {
                // Three original points plus six new knots; 0.5 is skipped together.
                assert_eq!(c.points.len(), 9);
                crate::sweep::loft_sections::runs::check(c).unwrap();
            }
        }
    }

    fn wire_at(curves: &[SectionCurve], g: f64) -> Point3 {
        let curves: Vec<(Plain, NurbCurve)> = curves
            .iter()
            .map(|c| {
                let p = plain_of(c).unwrap();
                let n = p.nurb().unwrap();
                (p, n)
            })
            .collect();
        wire_point(&curves, g).unwrap()
    }

    /// Refined for four rails, each line of a square becomes a cubic of eight even spans
    /// (`WARP_SPANS`) that is still the line: its point at every eighth of the way is the
    /// line's. Warped onto its corners pulled halfway in, the square is that smaller square
    /// (the affine move fits four points of a square exactly); with one corner pulled further,
    /// every guided corner still lands on its rail's point.
    #[test]
    fn a_square_refined_and_warped_onto_four_rails() {
        let square = square_lines();
        let columns: Vec<Vec<SectionCurve>> = square.iter().map(|c| vec![c.clone()]).collect();
        let refined: Vec<SectionCurve> = refine_for_rails(&columns, 4)
            .unwrap()
            .into_iter()
            .map(|mut col| col.remove(0))
            .collect();
        for (before, after) in square.iter().zip(&refined) {
            assert_eq!(after.degree, 3);
            assert_eq!(after.points.len(), 3 + 8);
            for i in 0..=8 {
                let f = f64::from(i) / 8.0;
                let (a, b) = (
                    wire_at(std::slice::from_ref(before), f),
                    wire_at(std::slice::from_ref(after), f),
                );
                assert!(a.distance(b) < 1e-12, "{a:?} vs {b:?}");
            }
        }
        let gs = [0.0, 1.0, 2.0, 3.0];
        let corners: Vec<Point3> = gs.iter().map(|&g| wire_at(&refined, g)).collect();
        let half: Vec<(Point3, Point3)> = corners.iter().map(|&p| (p, p * 0.5)).collect();
        let warped = warp_rail_station(&refined, &gs, &half, Vec3::Z, 20.0, false).unwrap();
        for (a, b) in refined.iter().zip(&warped) {
            for (p, q) in a.points.iter().zip(&b.points) {
                assert!(
                    (p[0] * 0.5 - q[0]).abs() < 1e-9
                        && (p[1] * 0.5 - q[1]).abs() < 1e-9
                        && q[2].abs() < 1e-9
                );
            }
        }
        let mut pulled = half.clone();
        pulled[0].1 = Point3::new(3.0, 3.0, 0.0);
        let warped = warp_rail_station(&refined, &gs, &pulled, Vec3::Z, 20.0, false).unwrap();
        for (&g, (_, q)) in gs.iter().zip(&pulled) {
            assert!(wire_at(&warped, g).distance(*q) < 1e-9);
        }
        // two rails do not warp a station
        assert!(warp_rail_station(&refined, &gs[..2], &half[..2], Vec3::Z, 20.0, false).is_err());
        // a normal not finite is refused, not turned into points not finite
        let nan = Vec3::new(f64::NAN, 0.0, 1.0);
        assert!(warp_rail_station(&refined, &gs, &half, nan, 20.0, false).is_err());
        // a line whose knots span nothing is not a curve to refine
        let mut flat = square[0].clone();
        flat.knots = vec![0.0; 4];
        assert!(refine_for_rails(&[vec![flat]], 4).is_err());
    }

    #[test]
    fn collinear_points_are_the_straight_ones() {
        let line = [
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(5.0, 5.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
        ];
        assert!(collinear(&line));
        let bent = [line[0], Point3::new(10.0, 10.0, 0.0), line[2]];
        assert!(!collinear(&bent));
    }

    #[test]
    fn arc_nurbs_builds_exact_rational_quadratic_arcs() {
        let (knots, ctrl) = arc_nurbs(
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 2.0),
            std::f64::consts::FRAC_PI_2,
        )
        .unwrap();
        assert_eq!(knots, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert_eq!(ctrl.len(), 3);
        let w = std::f64::consts::FRAC_1_SQRT_2;
        assert!((ctrl[0][0] - 10.0).abs() < 1e-12 && ctrl[0][1].abs() < 1e-12);
        assert!((ctrl[1][3] - w).abs() < 1e-12);
        assert!((ctrl[1][0] / w - 10.0).abs() < 1e-12 && (ctrl[1][1] / w - 10.0).abs() < 1e-12);
        assert!(ctrl[2][0].abs() < 1e-12 && (ctrl[2][1] - 10.0).abs() < 1e-12);

        let (k2, c2) = arc_nurbs(
            Point3::new(5.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
            Vec3::Z,
            std::f64::consts::PI,
        )
        .unwrap();
        assert_eq!(c2.len(), 5);
        assert_eq!(k2.len(), 8);

        assert!(arc_nurbs(Point3::ZERO, Point3::ZERO, Vec3::Z, 1.0).is_err());
        assert!(arc_nurbs(Point3::new(1.0, 0.0, 0.0), Point3::ZERO, Vec3::ZERO, 1.0).is_err());
        assert!(arc_nurbs(Point3::new(1.0, 0.0, 0.0), Point3::ZERO, Vec3::X, 1.0).is_err());
        assert!(arc_nurbs(Point3::new(1.0, 0.0, 0.0), Point3::ZERO, Vec3::Z, 0.0).is_err());
    }

    fn line_curve(a: Point3, b: Point3) -> Curve {
        Plain {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![a, b],
            weights: None,
        }
        .curve()
        .unwrap()
    }

    fn arc_curve(start: Point3, center: Point3, axis: Vec3, sweep: f64) -> Curve {
        let (knots, ctrl) = arc_nurbs(start, center, axis, sweep).unwrap();
        let (points, weights): (Vec<Point3>, Vec<f64>) = ctrl
            .into_iter()
            .map(|h| (Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]), h[3]))
            .unzip();
        Plain {
            degree: 2,
            knots,
            points,
            weights: Some(weights),
        }
        .curve()
        .unwrap()
    }

    #[test]
    fn a_rail_that_only_touches_a_plane_does_not_cross_it_there() {
        let k = Kernel::default();
        // touches z = 0 at x = 1, crosses it at x = 2.5
        let rail = Plain {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
            points: vec![
                Point3::new(0.0, 0.0, 1.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 1.0),
                Point3::new(3.0, 0.0, -1.0),
            ],
            weights: None,
        }
        .curve()
        .unwrap();
        let hits = rail_crossings_all(&k, &rail, Point3::ZERO, Vec3::Z).unwrap();
        assert!(
            matches!(hits.as_slice(), [(t, p)] if (t - 2.5).abs() < 1e-12 && (p.x - 2.5).abs() < 1e-12),
            "{hits:?}"
        );
        let in_span = |span| rail_crossing_in(&k, &rail, Point3::ZERO, Vec3::Z, span, 1e-3);
        assert!(
            in_span((0.5, 1.5)).is_err(),
            "only the touch is in the span"
        );
        assert!((in_span((0.5, 3.0)).unwrap().0 - 2.5).abs() < 1e-12);

        // the rail's own end in the plane is a crossing: a rail may start on its first section
        let start = Point3::new(0.0, 0.0, 1.0);
        let hits = rail_crossings_all(&k, &rail, start, Vec3::Z).unwrap();
        assert!(
            matches!(hits.as_slice(), [(t, _)] if *t == 0.0),
            "the start crosses, the touch at x = 2 does not: {hits:?}"
        );

        // a section on the touch is refused, though the rail crosses its plane elsewhere
        let on_touch = line_curve(Point3::new(0.9, 0.0, 0.0), Point3::new(1.1, 0.0, 0.0));
        let below = line_curve(Point3::new(2.65, 0.0, -0.5), Point3::new(2.85, 0.0, -0.5));
        let section = |z: f64, x: f64, curve| RailSection {
            origin: Point3::new(x, 0.0, z),
            normal: Vec3::Z,
            curves: vec![curve],
        };
        let err = loft_rails(
            &mut Kernel::default(),
            &[section(0.0, 1.0, &on_touch), section(-0.5, 2.75, &below)],
            &[&rail],
            &RailLoftOptions::new(1e-3),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("a rail has to pass through every section"),
            "{err}"
        );
    }

    #[test]
    fn a_rails_only_crossing_counts_only_in_its_span() {
        let k = Kernel::default();
        let rail = line_curve(Point3::ZERO, Point3::new(0.0, 0.0, 10.0));
        let at = Point3::new(0.0, 0.0, 5.0);
        let in_span = |span| rail_crossing_in(&k, &rail, at, Vec3::Z, span, 1e-3);
        assert!((in_span((0.4, 0.6)).unwrap().0 - 0.5).abs() < 1e-12);
        assert!((in_span((0.6, 0.4)).unwrap().0 - 0.5).abs() < 1e-12);
        // 1 mm past the span's end, and 0.0005 mm past it, within the loft's tolerance
        assert!(in_span((0.0, 0.4)).is_err());
        assert!((in_span((0.0, 0.49995)).unwrap().0 - 0.5).abs() < 1e-12);

        // a rail that goes 1 mm away and comes back within the tolerance of the span's start:
        // its crossing there is not the span's
        let looping = Plain {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            points: vec![
                Point3::new(0.0, 0.0, 1e-4),
                Point3::new(0.0, 0.0, 1.0),
                Point3::new(1.0, 0.0, 1.0),
                Point3::new(5e-4, 0.0, -1e-4),
                Point3::new(10.0, 0.0, 1.0),
            ],
            weights: None,
        }
        .curve()
        .unwrap();
        let low = Point3::new(0.0, 0.0, 6e-5);
        assert_eq!(
            rail_crossings_all(&k, &looping, low, Vec3::Z)
                .unwrap()
                .len(),
            2
        );
        assert!(rail_crossing_in(&k, &looping, low, Vec3::Z, (0.0, 1.0), 1e-3).is_err());
    }

    #[test]
    fn a_u_bend_railed_loft_brackets_crossings_to_each_span() {
        let mut k = Kernel::default();
        let l0 = line_curve(Point3::new(9.0, 0.0, 0.0), Point3::new(11.0, 0.0, 0.0));
        let l1 = line_curve(Point3::new(0.0, 0.0, 9.0), Point3::new(0.0, 0.0, 11.0));
        let l2 = line_curve(Point3::new(-9.0, 0.0, 0.0), Point3::new(-11.0, 0.0, 0.0));
        let rail = arc_curve(
            Point3::new(11.0, 0.0, 0.0),
            Point3::ZERO,
            Vec3::new(0.0, -1.0, 0.0),
            std::f64::consts::PI,
        );
        let s0 = RailSection {
            origin: Point3::new(10.0, 0.0, 0.0),
            normal: Vec3::Z,
            curves: vec![&l0],
        };
        let s1 = RailSection {
            origin: Point3::new(0.0, 0.0, 10.0),
            normal: Vec3::new(-1.0, 0.0, 0.0),
            curves: vec![&l1],
        };
        let s2 = RailSection {
            origin: Point3::new(-10.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, -1.0),
            curves: vec![&l2],
        };
        let opts = RailLoftOptions::new(1e-3);
        let loft = loft_rails(
            &mut k,
            &[s0.clone(), s1.clone(), s2.clone()],
            &[&rail],
            &opts,
        )
        .expect("U-bend railed loft must bracket crossings to each span");
        assert!(loft.bounds[0] <= 1e-3, "{:?}", loft.bounds);

        // Non-monotonic planar section order must be rejected.
        let err = loft_rails(&mut k, &[s0, s2, s1], &[&rail], &opts).unwrap_err();
        assert!(
            err.to_string()
                .contains("a guide rail turns back between sections"),
            "unexpected error for non-monotonic planar order: {err}"
        );

        // Two rails meeting at a closed section's seam (g = 0 vs g = n) must be rejected.
        let a0 = arc_curve(
            Point3::new(10.0, 0.0, 0.0),
            Point3::ZERO,
            Vec3::Z,
            std::f64::consts::PI,
        );
        let a1 = arc_curve(
            Point3::new(-10.0, 0.0, 0.0),
            Point3::ZERO,
            Vec3::Z,
            std::f64::consts::PI,
        );
        let b0 = arc_curve(
            Point3::new(10.0, 0.0, 10.0),
            Point3::new(0.0, 0.0, 10.0),
            Vec3::Z,
            std::f64::consts::PI,
        );
        let b1 = arc_curve(
            Point3::new(-10.0, 0.0, 10.0),
            Point3::new(0.0, 0.0, 10.0),
            Vec3::Z,
            std::f64::consts::PI,
        );
        let r_plus = line_curve(
            Point3::new(10.0, 1e-13, 0.0),
            Point3::new(10.0, 1e-13, 10.0),
        );
        let r_minus = line_curve(
            Point3::new(10.0, -1e-13, 0.0),
            Point3::new(10.0, -1e-13, 10.0),
        );
        let (g_plus, _, _) =
            closest_on_section(&k, &[&a0, &a1], None, Point3::new(10.0, 1e-13, 0.0)).unwrap();
        let (g_minus, _, _) =
            closest_on_section(&k, &[&a0, &a1], None, Point3::new(10.0, -1e-13, 0.0)).unwrap();
        assert!(
            g_plus < 0.5 && g_minus > 1.5,
            "expected opposite sides of closed seam: g_plus={g_plus}, g_minus={g_minus}"
        );
        let c0 = RailSection {
            origin: Point3::ZERO,
            normal: Vec3::Z,
            curves: vec![&a0, &a1],
        };
        let c1 = RailSection {
            origin: Point3::new(0.0, 0.0, 10.0),
            normal: Vec3::Z,
            curves: vec![&b0, &b1],
        };
        let closed_opts = RailLoftOptions {
            closed: true,
            ..RailLoftOptions::new(1e-3)
        };
        let err = loft_rails(&mut k, &[c0, c1], &[&r_plus, &r_minus], &closed_opts).unwrap_err();
        assert!(
            err.to_string()
                .contains("the two guide rails meet a section at the same point"),
            "unexpected error for closed-seam duplicate rails: {err}"
        );

        // Directly verify check_distinct_anchors uses physical points instead of wire parameters:
        // distinct physical points 10 mm apart with |g_a - g_b| = 1e-14 pass, while opposite-seam
        // parameters (g = 0.0 vs g = 2.0) at 2e-13 physical separation are rejected.
        let distinct = [
            vec![Anchor {
                g: 0.0,
                nudge: Vec3::ZERO,
                t: 0.0,
                hit: Point3::new(0.0, 0.0, 0.0),
            }],
            vec![Anchor {
                g: 1e-14,
                nudge: Vec3::ZERO,
                t: 0.0,
                hit: Point3::new(10.0, 0.0, 0.0),
            }],
        ];
        assert!(check_distinct_anchors(&distinct, 20.0).is_ok());

        let seam_dup = [
            vec![Anchor {
                g: 0.0,
                nudge: Vec3::ZERO,
                t: 0.0,
                hit: Point3::new(10.0, 1e-13, 0.0),
            }],
            vec![Anchor {
                g: 2.0,
                nudge: Vec3::ZERO,
                t: 0.0,
                hit: Point3::new(10.0, -1e-13, 0.0),
            }],
        ];
        let err = check_distinct_anchors(&seam_dup, 20.0).unwrap_err();
        assert!(
            err.to_string()
                .contains("the two guide rails meet a section at the same point"),
            "unexpected error for seam duplicate anchors: {err}"
        );
    }
}
