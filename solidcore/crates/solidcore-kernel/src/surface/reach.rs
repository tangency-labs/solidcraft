//! A bounded surface continued straight past the sides of its box where what it cuts lies
//! beyond them: the tool a split takes from a face whose surface ends inside what it cuts
//! (#32917; Split Body's #15508).
//!
//! **The model.** A face tool is its surface over its own box, continued past exactly those
//! sides of the box where a cut by it would end inside the target, until each such side has
//! left the target's box. An unbounded surface (a plane, a cylinder's or a cone's height) runs
//! on by itself; a bounded one (a B-spline's knot box) does not, so its cut stops at its edge.
//!
//! - **Which sides** ([`sides_meeting`]): side `s` of the box is continued when its iso-curve
//!   meets the target's inside: it meets a target face off that face's boundary, or (a solid)
//!   it lies inside the solid. A side that meets the target only on its rim is left: a cut along
//!   it ends on the target's boundary, and parts what it cuts. A point where the side meets the
//!   rim on an edge that lies on the tool's own surface counts as inside: after a split by the
//!   continued tool the cut's edges lie on the tool, and the side meets the target where the
//!   cut's edge inside the box meets the one past it, so the rule answers after the split as it
//!   did before (a side test that remakes the tool from the split body takes the same tool).
//!   An edge inside a sheet target (joining two of its faces, or a seam) is no rim, and a side
//!   closed to a point counts where the point is inside the target: it is refused there.
//! - **How** ([`continued_across`]): each such side by the kernel's one extension, Ruled
//!   ([`Surface::extended_sides`] with [`Continuity::Ruled`]): every row runs on straight along
//!   its end tangent, tangent continuous across the side, exact at any distance (one span by
//!   degree elevation of a line), the source's net and knots kept bit for bit. It is the rule
//!   the other tools already keep: a plane, a cylinder or cone along its axis, and an open
//!   sketch curve's end tangent all run on straight.
//! - **How far:** from a 64th of `R`, the diagonal of the box holding the region and the
//!   surface, doubling until the continuation's far side is proved outside the box holding both the
//!   region and the source: the control points of a thin piece along it, cut along the side
//!   until each piece's box misses that box (an axis plane apart from it). Every ruling starts
//!   inside that box, and a box is convex, so past its far end a ruling never comes back:
//!   every distance past the exit makes the same cut, and the doubling cannot change it. A distance
//!   whose rounding passes the tolerance (`R 2^n ε > tol`) is past what a straight ruling can
//!   mean at the part's size: the doubling stops there ([`doublings`], with the tolerance
//!   left to the strip's evaluation, a quarter of it over its degree).
//! - **Refused, with the reason** ([`NotContinued`]), never a crack and never a silent miss: a
//!   side that closes to a point or turns round an axis; the extension's own refusals; a
//!   continuation that folds before it leaves the region (its normal proved nonzero on every
//!   piece of the strip whose box meets the region, `certify_regular` at distance 0, else the
//!   fold found on a ruling); one whose far side never leaves (a ruling with no direction); a
//!   rational net whose product form rounds the source past a quarter of the tolerance.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion: the pieces are
//! cut on work lists bounded by [`MAX_DEPTH`].

use crate::blend::fillet_section::station::{as_b_spline, Nurbs};
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::nurbs_enclosure::nurbs_partials_over_box;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Vec3;
use crate::intersect::api_intersectors::{curve_face_contacts, Contact};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::offset::construction::sheets::{certify_regular, Regularity};
use crate::query::brep::BrepClassifier;
use crate::query::face::calculate_bounding_box;
use crate::query::face::p1::point_inside_face;
use crate::surface::extend::SideExtension;
use crate::surface::extend::{Continuity, ExtendRefusal};
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;
use crate::topology::brep::sheet::sheet_on;
use crate::topology::face::curve_on::curve_lies_on_face;
use crate::topology::{Brep, EdgeId, FaceId};
use crate::EntityRef;

/// How many times a piece is cut in two, at most, to prove it apart from the region or
/// regular: `2^MAX_DEPTH` pieces along a side.
pub const MAX_DEPTH: usize = 8;

/// Rulings a fold is looked for on, across a piece not proved regular.
const FOLD_RULINGS: usize = 9;

/// How many halvings of `R` the continuation's distance starts at ([`continued_across`]).
const START_HALVINGS: usize = 6;

/// `2^START_HALVINGS`.
const START_DIVISOR: f64 = 64.0;

/// The runs an edge is cut into to ask whether it lies on the tool beside where a side meets it
/// (`edge_on`).
const EDGE_RUNS: usize = 64;

/// Steps along a ruling a fold is bracketed in, before it is halved down.
const FOLD_STEPS: usize = 64;

/// Halvings of a fold's bracket: to the rounding of the distance.
const FOLD_HALVINGS: usize = 60;

/// Why a side of a surface is not continued ([`continued_across`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NotContinued {
    /// The side closes to a point there: a pole or an apex.
    ClosesToPoint,
    /// The surface turns round an axis there.
    RoundAxis,
    /// Continued straight on, it folds back on itself this far past the side, before it
    /// leaves the region.
    Folds(f64),
    /// Continued straight on, it is proved free of folds only this far past the side, short
    /// of leaving the region, though no fold was found.
    NotProvedRegular(f64),
    /// Its continuation keeps positive weights only up to this distance, where one is named.
    WeightVanishes(Option<f64>),
    /// Its continuation can't be made exactly past this distance, where one is named.
    NotExact(Option<f64>),
    /// Its far side never leaves the region: the surface has no direction across the side at
    /// some point. The distance is the last one tried.
    NoDirection(f64),
    /// The surface has no NURBS form to continue (an offset, a curve-bounded surface).
    NoNet,
}

/// A surface continued past some sides of its box ([`continued_across`]).
#[derive(Debug, Clone)]
pub struct Continued {
    /// The whole continued surface: the source over its own box, bit for bit, and the
    /// continuation past the sides.
    pub surface: Surface,
    /// The pieces of [`Continued::surface`] outside the source's box: a strip past each side
    /// continued and a corner where two meet, each its own surface over its own box.
    pub pieces: Vec<Surface>,
    /// How far each side of the source's box was continued, in [`BoxSide::ALL`]'s order
    /// (`None`: not continued).
    pub reach: [Option<f64>; 4],
    /// How far the result over the source's box is from the source
    /// ([`crate::surface::extend::ExtendedSides::source`]).
    pub source: f64,
}

/// What a surface is continued into ([`sides_meeting`]): faces of a B-rep, and with `solid`
/// the solid they bound.
pub struct Target<'a> {
    /// The B-rep.
    pub brep: &'a mut Brep,
    /// The faces a cut is made in (every face of a solid for Split Body).
    pub faces: &'a [FaceId],
    /// Whether the B-rep is a solid whose inside counts.
    pub solid: bool,
}

/// The box of faces `faces` of `brep`, the region a continuation has to leave; `None` for no
/// faces.
///
/// # Errors
///
/// Those of the faces' boxes.
pub fn faces_box(k: &Kernel, brep: &mut Brep, faces: &[FaceId]) -> Result<Option<Extent3d>> {
    let mut region: Option<Extent3d> = None;
    for &f in faces {
        let bx = calculate_bounding_box(k, &mut *brep, f, false)?;
        region = Some(region.map_or(bx, |r| r.union(&bx)));
    }
    Ok(region)
}

/// How many times a reach of `reach` doubles before its rounding passes `tol`: the least `n`
/// with `reach 2^n ε > tol` (at least 1, at most 64). Past it a straight ruling's far end is
/// known only to more than the part's tolerance, so a far side not yet out of the region
/// never will be.
#[must_use]
pub fn doublings(reach: f64, tol: f64) -> usize {
    let ratio = tol / (reach * f64::EPSILON);
    if !(ratio.is_finite() && ratio > 1.0) {
        return 1;
    }
    let mut n = 1usize;
    let mut at = 2.0_f64;
    while at <= ratio && n < 64 {
        at *= 2.0;
        n += 1;
    }
    n
}

/// The iso-curve of `s` along side `side` of its box `dom`, exactly (a B-spline's own row).
///
/// # Errors
///
/// Those of [`Surface::create_iso_parametric_curve`].
pub fn side_curve(k: &Kernel, s: &Surface, dom: &Extent2d, side: BoxSide) -> Result<Curve> {
    let param = if side.is_u() {
        SurfParamType::U
    } else {
        SurfParamType::V
    };
    Ok(
        s.create_iso_parametric_curve(k, param, side.at(dom), 0.0, Some(dom), false)?
            .curve,
    )
}

/// The sides of `s`'s natural box whose iso-curve meets `target`'s inside (module docs), in
/// [`BoxSide::ALL`]'s order: a side that meets a face of `target.faces` off its boundary, or at
/// one point on the boundary where an edge through it lies on `s` (within `tol`); with
/// `target.solid`, also one that runs inside the solid between where it meets faces. A side
/// at an unbounded parameter, or of no length, is not asked.
///
/// # Errors
///
/// Those of the iso-curves, the curve/face solve and classification, the solid's point
/// classification, and of making a sheet on `s` for the edge test.
pub fn sides_meeting(
    k: &mut Kernel,
    s: &Surface,
    target: &mut Target<'_>,
    tol: f64,
) -> Result<Vec<BoxSide>> {
    let dom = s.natural_uv_domain_with_nurb(k)?;
    let mut sheet: Option<(Brep, FaceId)> = None;
    let mut out = Vec::new();
    for side in BoxSide::ALL {
        if !side.at(&dom).is_finite() {
            continue;
        }
        if s.side_diameter(k, &dom, side)?.upper <= 0.0 {
            // A side closed to a point: asked when the point is inside the target, where a cut
            // ends at it, so that it is refused for closing there ([`continued_across`]). The
            // pole of a surface closed round it (a dome) is no edge, and is not asked.
            let along = if side.is_u() {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            if !s.is_closed(k, &dom, along, None, false)?.0
                && point_meets(k, s, &dom, side, target, tol)?
            {
                out.push(side);
            }
            continue;
        }
        let curve = side_curve(k, s, &dom, side)?;
        if side_meets(k, s, &curve, target, &mut sheet, tol)? {
            out.push(side);
        }
    }
    Ok(out)
}

/// Whether side `side` of `s`'s box `dom`, closed to a point, has that point inside `target`:
/// inside one of its faces (off their edges), or inside the solid.
fn point_meets(
    k: &mut Kernel,
    s: &Surface,
    dom: &Extent2d,
    side: BoxSide,
    target: &mut Target<'_>,
    tol: f64,
) -> Result<bool> {
    let at = side.at(dom);
    let uv = if side.is_u() {
        Point2::new(at, 0.5 * (dom.v_min() + dom.v_max()))
    } else {
        Point2::new(0.5 * (dom.u_min() + dom.u_max()), at)
    };
    let p = s.evaluate_point(k, uv)?;
    for &f in target.faces {
        if point_inside_face(k, target.brep, f, p, tol)? {
            return Ok(true);
        }
    }
    if !target.solid {
        return Ok(false);
    }
    let zone = brep_zone_tol_3d(k, target.brep, SmallTopoType::NormalSize);
    let brep: &Brep = target.brep;
    let mut classifier = BrepClassifier::of_brep(brep);
    let pc = classifier.point_3d_classify(k, p, zone, true)?;
    if let (PointClassType::Region, Some(EntityRef::Region(r))) = (pc.point_class(), pc.object()) {
        return region_material(classifier.brep(), r);
    }
    Ok(false)
}

/// Whether `curve`, a side of `s`, meets `target`'s inside ([`sides_meeting`]).
fn side_meets(
    k: &mut Kernel,
    s: &Surface,
    curve: &Curve,
    target: &mut Target<'_>,
    sheet: &mut Option<(Brep, FaceId)>,
    tol: f64,
) -> Result<bool> {
    let mut at: Vec<f64> = Vec::new();
    for &f in target.faces {
        for c in curve_face_contacts(k, curve, target.brep, f, tol)? {
            at.extend(c.t);
            let point = c.t[0] == c.t[1];
            let edges = match c.contact {
                Contact::Inside => return Ok(true),
                // an edge inside a sheet target (two of its uses on the listed faces, a seam
                // included) is no rim: the cut runs on across it
                Contact::Edge(e) if !target.solid && inner_edge(target.brep, e, target.faces)? => {
                    return Ok(true)
                }
                Contact::Edge(e) if point => vec![e],
                Contact::Vertex(v) if point => {
                    crate::topology::vertex::edges(target.brep, v, Some(f))?
                }
                _ => Vec::new(),
            };
            let here = curve.evaluate_point(k, c.t[0])?;
            for e in edges {
                if edge_on(k, target.brep, e, here, s, sheet, tol)? {
                    return Ok(true);
                }
            }
        }
    }
    if !target.solid {
        return Ok(false);
    }
    // Between where it meets the faces (and its ends) the curve is wholly inside the solid or
    // wholly outside it: one point of each run says which.
    let ivl = curve.natural_interval();
    at.push(ivl.min());
    at.push(ivl.max());
    at.sort_by(f64::total_cmp);
    at.dedup();
    let zone = brep_zone_tol_3d(k, target.brep, SmallTopoType::NormalSize);
    let points = at
        .windows(2)
        .filter_map(|w| match w {
            [a, b] if b > a => Some(curve.evaluate_point(k, 0.5 * (a + b))),
            _ => None,
        })
        .collect::<Result<Vec<_>>>()?;
    let brep: &Brep = target.brep;
    let mut classifier = BrepClassifier::of_brep(brep);
    for p in points {
        let pc = classifier.point_3d_classify(k, p, zone, true)?;
        if let (PointClassType::Region, Some(EntityRef::Region(r))) =
            (pc.point_class(), pc.object())
        {
            if region_material(classifier.brep(), r)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether edge `e` of `b` is used twice or more by `faces` (it joins two of them, or is a seam
/// of one): inside the sheet they make, not on its rim.
fn inner_edge(b: &Brep, e: EdgeId, faces: &[FaceId]) -> Result<bool> {
    let mut uses = 0usize;
    for eu in crate::topology::edge::edgeuses(b, e, None, None)? {
        if !crate::topology::edgeuse::p1::is_loop_edgeuse(b, eu)? {
            continue;
        }
        if crate::topology::edgeuse::p1::face(b, eu)?.is_some_and(|f| faces.contains(&f)) {
            uses += 1;
        }
    }
    Ok(uses >= 2)
}

/// Whether edge `e` of `b` lies on `s` over its box (within `tol`) beside `at`, the point where a
/// side meets it, by a one-face sheet on `s` made once ([`curve_lies_on_face`]). Only the
/// edge's runs next to `at` are asked, one on either side of it (the edge cut in
/// [`EDGE_RUNS`]): an edge a split by the continued tool made may run on past the box over the
/// continuation, off `s`, joined into one with the cut's piece on it.
fn edge_on(
    k: &mut Kernel,
    b: &Brep,
    e: EdgeId,
    at: Vec3,
    s: &Surface,
    sheet: &mut Option<(Brep, FaceId)>,
    tol: f64,
) -> Result<bool> {
    let Some(curve) = crate::topology::edge::curve(b, e)? else {
        return Ok(false);
    };
    let curve = curve.copy(k)?;
    let interval = crate::topology::edge::interval(b, e)?;
    let (t0, t1) = (interval.min(), interval.max());
    if !(t0.is_finite() && t1.is_finite() && t1 > t0) {
        return Ok(false);
    }
    let step = (t1 - t0) / EDGE_RUNS as f64;
    let mut nearest = (0usize, f64::INFINITY);
    for i in 0..=EDGE_RUNS {
        let d = curve.evaluate_point(k, t0 + step * i as f64)?.distance(at);
        if d < nearest.1 {
            nearest = (i, d);
        }
    }
    if sheet.is_none() {
        *sheet = Some(sheet_on(k, s.copy(k)?, tol)?);
    }
    let Some((sb, sf)) = sheet.as_mut() else {
        return Ok(false);
    };
    let i = nearest.0;
    for (a, z) in [
        (i.checked_sub(1), Some(i)),
        (Some(i), (i < EDGE_RUNS).then_some(i + 1)),
    ] {
        let (Some(a), Some(z)) = (a, z) else { continue };
        let run = Extent1d::from_min_max(t0 + step * a as f64, t0 + step * z as f64);
        if curve_lies_on_face(k, sb, *sf, &curve, run, tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `s` continued straight (Ruled) past each side of `sides` until its far side there is
/// proved outside `region`, as the module docs say, or why not. `tol` is the tolerance of what
/// the continuation cuts.
///
/// # Errors
///
/// The kernel's errors from the extension (other than its refusals, which are
/// [`NotContinued`]), the boxes, the regularity proof and the splits.
pub fn continued_across(
    k: &Kernel,
    s: &Surface,
    sides: &[BoxSide],
    region: &Extent3d,
    tol: f64,
) -> Result<std::result::Result<Continued, NotContinued>> {
    let source = s.natural_uv_domain_with_nurb(k)?;
    for side in sides {
        if s.side_diameter(k, &source, *side)?.upper <= 0.0 {
            return Ok(Err(NotContinued::ClosesToPoint));
        }
    }
    let Some(net) = as_b_spline(k, s)? else {
        return Ok(Err(NotContinued::NoNet));
    };
    let Some(own) = net.piece_box(&source) else {
        return Ok(Err(NotContinued::NoNet));
    };
    let size = own.union(region).size();
    let reach = size.length().max(tol);
    let mut region = *region;
    region.expand_absolute(tol);
    // The exit is proved against the box holding the source too: every ruling starts in it, so
    // one whose far end is outside it never comes back into it (a box is convex), and every
    // distance past that makes the same cut. Outside the region alone, a ruling that starts
    // beside it could still be on its way in.
    let bound = own.union(&region);
    // Evaluating a strip whose control points are about `D` across rounds by about `p D ε`
    // (`p` its degree), so the doubling stops where that passes the quarter of the tolerance
    // the source is kept to.
    let p = net
        .degree(SurfParamType::U)
        .max(net.degree(SurfParamType::V))
        .max(1);
    let budget = 0.25 * tol / p as f64;
    // From a 64th of `R`, so the distance taken is within twice the least that leaves: every
    // distance past the exit makes the same cut, and the shortest keeps the strip's net
    // nearest the source's (a long one can make a net SMLib refuses as doubling back).
    let mut distance = reach / START_DIVISOR;
    for _ in 0..doublings(reach, budget) + START_HALVINGS {
        let e = match s.extended_sides(k, sides, Continuity::Ruled, distance) {
            Ok(e) => e,
            Err(SolidError::ExtendRefused {
                refusal,
                distance: d,
                ..
            }) => {
                return Ok(Err(match refusal {
                    ExtendRefusal::WeightVanishes => NotContinued::WeightVanishes(d),
                    ExtendRefusal::PastPole | ExtendRefusal::PastApex => {
                        NotContinued::ClosesToPoint
                    }
                    ExtendRefusal::OverATurn => NotContinued::RoundAxis,
                    _ => NotContinued::NotExact(d),
                }))
            }
            Err(e) => return Err(e),
        };
        let mut reached = [None; 4];
        for ((done, side), slot) in e.sides.iter().zip(BoxSide::ALL).zip(reached.iter_mut()) {
            if !sides.contains(&side) {
                continue;
            }
            match done {
                SideExtension::Extended(_) => *slot = Some(distance),
                SideExtension::Collapsed | SideExtension::UpToLimit(_) => {
                    return Ok(Err(NotContinued::ClosesToPoint))
                }
                SideExtension::AroundAxis => return Ok(Err(NotContinued::RoundAxis)),
                SideExtension::Unchanged => return Ok(Err(NotContinued::NotExact(None))),
                // a closed direction, or a plane's unbounded side: nothing to continue
                SideExtension::Closed | SideExtension::Unbounded | SideExtension::NotAsked => {}
            }
        }
        if e.source > 0.25 * tol || e.extension > 0.25 * tol {
            return Ok(Err(NotContinued::NotExact(None)));
        }
        let grown = e.surface;
        let dom = grown.natural_uv_domain_with_nurb(k)?;
        let Some(grown_net) = as_b_spline(k, &grown)? else {
            return Ok(Err(NotContinued::NoNet));
        };
        let mut out = true;
        for (side, slot) in BoxSide::ALL.into_iter().zip(&reached) {
            if slot.is_some() && !far_side_out(&grown_net, &source, &dom, side, &bound) {
                out = false;
                break;
            }
        }
        if !out {
            distance *= 2.0;
            continue;
        }
        for (side, slot) in BoxSide::ALL.into_iter().zip(&reached) {
            if slot.is_none() {
                continue;
            }
            if let Some(why) = strip_folds(k, &grown, &grown_net, &source, &dom, side, &region)? {
                return Ok(Err(why));
            }
        }
        let pieces = outside_pieces(k, &grown, &source, &reached)?;
        return Ok(Ok(Continued {
            surface: grown,
            pieces,
            reach: reached,
            source: e.source,
        }));
    }
    // the loop doubles after each distance it tries
    Ok(Err(NotContinued::NoDirection(0.5 * distance)))
}

/// The parameter box of the strip `dom` grew past side `side` of `source`: from the source's
/// side to the grown box's, across the grown box along the side.
fn strip(source: &Extent2d, dom: &Extent2d, side: BoxSide) -> Extent2d {
    let (u0, u1, v0, v1) = (dom.u_min(), dom.u_max(), dom.v_min(), dom.v_max());
    match side {
        BoxSide::UMin => Extent2d::from_bounds(u0, v0, source.u_min(), v1),
        BoxSide::UMax => Extent2d::from_bounds(source.u_max(), v0, u1, v1),
        BoxSide::VMin => Extent2d::from_bounds(u0, v0, u1, source.v_min()),
        BoxSide::VMax => Extent2d::from_bounds(u0, source.v_max(), u1, v1),
    }
}

/// `b` cut in two halves across its longer side in parameters (`along_u`: across u only).
fn halves(b: &Extent2d, along_u: Option<bool>) -> [Extent2d; 2] {
    let cut_u = along_u.unwrap_or_else(|| b.u_max() - b.u_min() >= b.v_max() - b.v_min());
    if cut_u {
        let m = 0.5 * (b.u_min() + b.u_max());
        [
            Extent2d::from_bounds(b.u_min(), b.v_min(), m, b.v_max()),
            Extent2d::from_bounds(m, b.v_min(), b.u_max(), b.v_max()),
        ]
    } else {
        let m = 0.5 * (b.v_min() + b.v_max());
        [
            Extent2d::from_bounds(b.u_min(), b.v_min(), b.u_max(), m),
            Extent2d::from_bounds(b.u_min(), m, b.u_max(), b.v_max()),
        ]
    }
}

/// Whether the box of the piece of `net` over `b` misses `region` (an axis plane parts them);
/// `false` where no box is certain.
fn misses(net: &BSplineSurface, b: &Extent2d, region: &Extent3d) -> bool {
    net.piece_box(b)
        .is_some_and(|bx| bx.min_distance_squared(region) > 0.0)
}

/// Whether the far side of the strip past `side` lies outside `region` (the box holding the
/// source and what it cuts, so no ruling comes back): a thin piece along it
/// (a sixteenth of the strip across), cut along the side until each part's control points'
/// box misses the region, [`MAX_DEPTH`] cuts at most.
fn far_side_out(
    net: &BSplineSurface,
    source: &Extent2d,
    dom: &Extent2d,
    side: BoxSide,
    region: &Extent3d,
) -> bool {
    let s = strip(source, dom, side);
    let (u0, u1, v0, v1) = (s.u_min(), s.u_max(), s.v_min(), s.v_max());
    let thin = match side {
        BoxSide::UMin => Extent2d::from_bounds(u0, v0, u0 + (u1 - u0) / 16.0, v1),
        BoxSide::UMax => Extent2d::from_bounds(u1 - (u1 - u0) / 16.0, v0, u1, v1),
        BoxSide::VMin => Extent2d::from_bounds(u0, v0, u1, v0 + (v1 - v0) / 16.0),
        BoxSide::VMax => Extent2d::from_bounds(u0, v1 - (v1 - v0) / 16.0, u1, v1),
    };
    // cut along the side: across the other parameter
    let along_u = Some(!side.is_u());
    let mut work = vec![(thin, 0usize)];
    while let Some((b, depth)) = work.pop() {
        if misses(net, &b, region) {
            continue;
        }
        if depth >= MAX_DEPTH {
            return false;
        }
        for h in halves(&b, along_u) {
            work.push((h, depth + 1));
        }
    }
    true
}

/// Why the strip of `grown` past `side` is refused for folding inside `region`, or `None`:
/// every piece whose box meets the region proved regular (`certify_regular` at distance 0:
/// its normal nowhere zero), cut in halves [`MAX_DEPTH`] times at most; a piece still not
/// proved is looked into along its rulings for a fold ([`fold_on_rulings`]).
fn strip_folds(
    k: &Kernel,
    grown: &Surface,
    net: &BSplineSurface,
    source: &Extent2d,
    dom: &Extent2d,
    side: BoxSide,
    region: &Extent3d,
) -> Result<Option<NotContinued>> {
    let Some(nurb) = net.gw_nurb() else {
        return Ok(Some(NotContinued::NoNet));
    };
    let mut work = vec![(strip(source, dom, side), 0usize)];
    while let Some((b, depth)) = work.pop() {
        if misses(net, &b, region) {
            continue;
        }
        let r = certify_regular(
            k,
            nurb,
            0.0,
            Some([b.u_min(), b.u_max(), b.v_min(), b.v_max()]),
        )?;
        if r == Regularity::Regular {
            continue;
        }
        if depth < MAX_DEPTH {
            for h in halves(&b, None) {
                work.push((h, depth + 1));
            }
            continue;
        }
        let whole = strip(source, dom, side);
        return fold_on_rulings(k, grown, net, source, &whole, &b, side).map(Some);
    }
    Ok(None)
}

/// A fold of the strip `whole` past `side`, where its piece `piece` is not proved regular: on
/// [`FOLD_RULINGS`] rulings across the whole strip, each looked along from the side as far as
/// the piece reaches, the first point where the normal turns against the side's normal there
/// (bracketed in [`FOLD_STEPS`] steps, then halved), and its distance from the side, the least
/// on any of them ([`NotContinued::Folds`]); none found, the distance from the side to the
/// piece ([`NotContinued::NotProvedRegular`]).
fn fold_on_rulings(
    k: &Kernel,
    grown: &Surface,
    net: &BSplineSurface,
    source: &Extent2d,
    whole: &Extent2d,
    piece: &Extent2d,
    side: BoxSide,
) -> Result<NotContinued> {
    let cn = Nurbs::of(net)?;
    let at = side.at(source);
    // (along the side, across it) as (u, v)
    let uv = |t: f64, s: f64| {
        if side.is_u() {
            Point2::new(s, t)
        } else {
            Point2::new(t, s)
        }
    };
    let normal = |p: Point2| -> Option<Vec3> {
        let d = nurbs_partials_over_box(&cn, p.x, p.x, p.y, p.y, 1, 0).ok()?;
        let (su, sv) = (d.at(1, 0), d.at(0, 1));
        let su = Vec3::new(su.x.mid(), su.y.mid(), su.z.mid());
        let sv = Vec3::new(sv.x.mid(), sv.y.mid(), sv.z.mid());
        Some(su.cross(sv))
    };
    // the rulings across the whole strip along the side, so the nearest fold is among them;
    // each looked along as far as the piece reaches from the side
    let (t0, t1, s0, s1) = if side.is_u() {
        (whole.v_min(), whole.v_max(), piece.u_min(), piece.u_max())
    } else {
        (whole.u_min(), whole.u_max(), piece.v_min(), piece.v_max())
    };
    // the far end of the piece from the side
    let far = if (s0 - at).abs() > (s1 - at).abs() {
        s0
    } else {
        s1
    };
    let mut least: Option<f64> = None;
    for i in 0..FOLD_RULINGS {
        let t = t0 + (t1 - t0) * (i as f64) / ((FOLD_RULINGS - 1) as f64);
        let Some(n0) = normal(uv(t, at)) else {
            continue;
        };
        let turned = |s: f64| normal(uv(t, s)).is_some_and(|n| n.dot(n0) <= 0.0);
        let mut lo = at;
        let mut hi = None;
        for j in 1..=FOLD_STEPS {
            let s = at + (far - at) * (j as f64) / (FOLD_STEPS as f64);
            if turned(s) {
                hi = Some(s);
                break;
            }
            lo = s;
        }
        let Some(mut hi) = hi else { continue };
        for _ in 0..FOLD_HALVINGS {
            let m = 0.5 * (lo + hi);
            if turned(m) {
                hi = m;
            } else {
                lo = m;
            }
        }
        let p0 = grown.evaluate_point(k, uv(t, at))?;
        let p = grown.evaluate_point(k, uv(t, hi))?;
        let d = p.distance(p0);
        least = Some(least.map_or(d, |l: f64| l.min(d)));
    }
    if let Some(d) = least {
        return Ok(NotContinued::Folds(d));
    }
    let near = if (s0 - at).abs() < (s1 - at).abs() {
        s0
    } else {
        s1
    };
    let mid = 0.5 * (t0 + t1);
    let p0 = grown.evaluate_point(k, uv(mid, at))?;
    let p = grown.evaluate_point(k, uv(mid, near))?;
    Ok(NotContinued::NotProvedRegular(p.distance(p0)))
}

/// The pieces of `grown` outside the box `source` (the strips past the sides `reached` names
/// and the corners between two of them), each split off exactly at the source's sides.
fn outside_pieces(
    k: &Kernel,
    grown: &Surface,
    source: &Extent2d,
    reached: &[Option<f64>; 4],
) -> Result<Vec<Surface>> {
    let [u_lo, u_hi, v_lo, v_hi] = reached.map(|r| r.is_some());
    // the columns across u: (piece, whether it is the source's own column)
    let mut columns: Vec<(Surface, bool)> = Vec::new();
    let mut rest = grown.copy(k)?;
    if u_lo {
        let (low, high) = rest.split_at(k, source.u_min(), SurfParamType::U)?;
        columns.push((low, false));
        rest = high;
    }
    if u_hi {
        let (low, high) = rest.split_at(k, source.u_max(), SurfParamType::U)?;
        columns.push((low, true));
        columns.push((high, false));
    } else {
        columns.push((rest, true));
    }
    let mut out = Vec::new();
    for (column, own) in columns {
        let mut rest = column;
        let mut cells: Vec<(Surface, bool)> = Vec::new();
        if v_lo {
            let (low, high) = rest.split_at(k, source.v_min(), SurfParamType::V)?;
            cells.push((low, false));
            rest = high;
        }
        if v_hi {
            let (low, high) = rest.split_at(k, source.v_max(), SurfParamType::V)?;
            cells.push((low, true));
            cells.push((high, false));
        } else {
            cells.push((rest, true));
        }
        for (cell, own_row) in cells {
            if !(own && own_row) {
                out.push(cell);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as Net;

    fn k() -> Kernel {
        Kernel::default()
    }

    /// A bilinear (degree 1 × 1) patch through four corners: the first pair the row u = 0 (v
    /// running from the first corner to the second), the second pair the row u = 1.
    fn bilinear(c: [[f64; 3]; 4]) -> Surface {
        let p = |q: [f64; 3]| CPoint::new(q[0], q[1], q[2], NOW);
        let rows = vec![vec![p(c[0]), p(c[1])], vec![p(c[2]), p(c[3])]];
        let n = Net::new(
            rows,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&n))
    }

    fn region(lo: [f64; 3], hi: [f64; 3]) -> Extent3d {
        Extent3d::from_bounds(lo[0], lo[1], lo[2], hi[0], hi[1], hi[2])
    }

    #[test]
    fn the_doubling_stops_where_the_rounding_passes_the_tolerance() {
        // 100 · 2^n · ε > 1e-6 first at n = 26 (2^25 = 3.4e7 < 1e-8 / ε = 4.5e7 < 2^26)
        assert_eq!(doublings(100.0, 1e-6), 26);
        assert_eq!(doublings(1.0, 0.0), 1);
        assert_eq!(doublings(f64::NAN, 1e-6), 1);
    }

    /// A flat strip on z = 0 (x 0…100, y 0…120) continued past its y sides into a region
    /// y −10…130 stays on its plane and its own box keeps its net: the far sides leave the
    /// region, and the pieces past it are the two strips.
    #[test]
    fn a_flat_strip_runs_on_in_its_plane_past_the_region() {
        let s = bilinear([
            [0.0, 0.0, 0.0],
            [0.0, 120.0, 0.0],
            [100.0, 0.0, 0.0],
            [100.0, 120.0, 0.0],
        ]);
        let kk = k();
        let c = continued_across(
            &kk,
            &s,
            &[BoxSide::VMin, BoxSide::VMax],
            &region([20.0, -10.0, -30.0], [30.0, 130.0, 30.0]),
            1e-6,
        )
        .unwrap()
        .unwrap();
        assert_eq!(c.source, 0.0);
        assert_eq!(c.pieces.len(), 2);
        assert!(c.reach[0].is_none() && c.reach[1].is_none());
        assert!(c.reach[2].is_some() && c.reach[3].is_some());
        let dom = c.surface.natural_uv_domain_with_nurb(&kk).unwrap();
        for v in [dom.v_min(), dom.v_max()] {
            let p = c.surface.evaluate_point(&kk, Point2::new(0.5, v)).unwrap();
            assert!(p.z.abs() <= 1e-9, "{p:?}");
            assert!(p.y < -10.0 || p.y > 130.0, "{p:?}");
        }
    }

    /// A flat trapezoid on y = 0 narrowing up, (−10, 0, 0) to (10, 0, 0) below and (−5, 0, 10)
    /// to (5, 0, 10) above, continued up past z = 10 into a region reaching z = 40: its
    /// rulings meet at (0, 0, 20), where its width is gone and its normal turns over. The
    /// middle ruling gets there first, 10 past the side (the outer ones √125 = 11.18).
    #[test]
    fn a_strip_whose_rulings_meet_inside_the_region_is_refused_for_folding() {
        let s = bilinear([
            [-10.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [-5.0, 0.0, 10.0],
            [5.0, 0.0, 10.0],
        ]);
        let kk = k();
        let r = continued_across(
            &kk,
            &s,
            &[BoxSide::UMax],
            &region([-30.0, -5.0, -5.0], [30.0, 5.0, 40.0]),
            1e-6,
        )
        .unwrap();
        match r {
            Err(NotContinued::Folds(d)) => assert!((d - 10.0).abs() <= 1e-6, "{d}"),
            other => panic!("{other:?}"),
        }
    }

    /// A strip that narrows to a point at its side (a row of one point) is left: it closes to
    /// a point there.
    #[test]
    fn a_side_that_closes_to_a_point_is_refused() {
        let s = bilinear([
            [-10.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 0.0, 10.0],
            [0.0, 0.0, 10.0],
        ]);
        let kk = k();
        let r = continued_across(
            &kk,
            &s,
            &[BoxSide::UMax],
            &region([-30.0, -5.0, -5.0], [30.0, 5.0, 40.0]),
            1e-6,
        )
        .unwrap();
        assert_eq!(r.map(|c| c.reach), Err(NotContinued::ClosesToPoint));
    }
}
