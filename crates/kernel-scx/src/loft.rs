//! Solid lofts through closed sections, and from one to a point.
//!
//! Each wall is named by every segment it runs over, the segments numbered through the sections in
//! order, and the caps by their end. What scx 0.10.0 builds in another shape than was drawn, without a
//! word, is not asked of it:
//!
//! - between two rails: it draws the loft in where they turn round it, and turns it over where they pass
//!   each other;
//! - between sections along a rail that bends, which they don't say how to follow (scx issues 3674 and 4397):
//!   it may size them, carry them aside or wind round them;
//! - through three or more sections with curves: it spaces them by their control points, and solidcore by
//!   points on the curves.
//!
//! Nor are sections with holes, as it takes none here, nor of the Loft feature's settings its connectors, how it
//! leaves its ends and circles that keep where they start.

mod words;

use cad_geom::prelude::*;
use scx_brep::op::{Cx, Outcome as _};
use scx_brep::{Document, FaceId};
use scx_make::loft::{Loft, LoftCertificate, LoftEnd, LoftError, LoftFaces, LoftRefusal, LoftRules, Section};
use scx_make::{Made, MakeError};
use scx_num::units::{Accuracy, Length};
use scx_nurbs::{KnotVector, NurbsCurve};
use scx_surface::certificate::SpanBound;
use solidcraft_kernel_api::fit::trimmed_mm;
use solidcraft_kernel_api::history::FaceOrigin;
use solidcraft_kernel_api::op_values::LoftShape;
use solidcraft_kernel_api::{BackendError, Loop2, Note, PathSpan, Plane, RailFit, Region2, Seg2, Vec2, Vec3};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::drawn::{invalid, segment};
use crate::frame::{frame, point};
use crate::primitive::{cap, side};
use crate::refusal::{fault, not_asked};
use crate::sweep::{SMOOTH, corner, fit, solid};
use crate::warned;

const WHAT: &str = "loft";
/// How near (mm) a loft is held to its rails where scx can build it so.
const NEAR_RAIL: f64 = 1e-2;
/// How far a rail may miss a section and still be on it, as a part of the loft's size: solidcore's.
const RAIL_REACH: f64 = 1e-4;

/// The loft through the closed `sections`, along `rails` if any.
///
/// # Errors
/// scx refuses the loft, or the work was cancelled.
pub(crate) fn through(sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>], how: RailFit) -> Result<ScxBody, BackendError> {
    let given: Vec<(&Plane, &Loop2)> = sections.iter().map(|(plane, lp)| (plane, lp)).collect();
    spaced_alike(&given)?;
    if rails.iter().any(|rail| bends(rail)) {
        return Err(not_asked(WHAT, "scx can't tell from the sections how to follow a guide rail that bends"));
    }
    let read = given.iter().map(|(plane, lp)| section(plane, lp)).collect::<Result<Vec<_>, _>>()?;
    let (made, notes) = if rails.is_empty() {
        (with_cx(WHAT, &Document::default(), |cx| scx_make::loft::loft_piecewise(&read, cx).map_err(|e| words::refused(&e)))?, Vec::new())
    } else {
        let (rails, loft) = (guides(&given, rails)?, Loft::new().with_rules(rules(how)));
        along_rails(&given, |within, cx| scx_make::loft::loft_rails(&read, &loft, &rails, fit(how), within, cx))?
    };
    named(made, notes, &given)
}

/// [`through`] sections that may have holes.
pub(crate) fn through_regions(sections: &[(Plane, Region2)]) -> Result<ScxBody, BackendError> {
    let outlines: Vec<(Plane, Loop2)> = outlines(sections)?.into_iter().map(|(plane, lp)| (*plane, lp.clone())).collect();
    through(&outlines, &[], RailFit::Scale)
}

/// [`through_regions`] as the Loft feature asks for it: `joins` says of each segment, through the sections in
/// order, whether it goes on the drawn curve of the one before it, and the pieces of one curve make one wall.
///
/// How `shape` spaces the sections, and by what its ends leave, changes none of the lofts asked of scx: through
/// two sections or through sections of lines, between free ends.
///
/// # Errors
/// As [`through`], and where `shape` asks for what isn't asked of scx.
pub(crate) fn through_drawn(sections: &[(Plane, Region2)], joins: &[bool], shape: &LoftShape) -> Result<ScxBody, BackendError> {
    let given = outlines(sections)?;
    if !shape.connectors.is_empty() {
        return Err(not_asked(WHAT, "connectors say which points of the sections go together"));
    }
    if !(shape.free_ends() && shape.leaves_default()) {
        return Err(not_asked(WHAT, "the loft says how it leaves an end"));
    }
    if !shape.align_circle_seams {
        return Err(not_asked(WHAT, "circles keep where they start"));
    }
    spaced_alike(&given)?;
    let mut read = Vec::new();
    let mut rest = joins;
    for (plane, lp) in &given {
        let (of, after) = rest.split_at_checked(lp.segs.len()).ok_or_else(|| invalid("a loft's sections have more segments than it was told of"))?;
        rest = after;
        read.push(section(plane, lp)?.with_joins(of.to_vec()));
    }
    let made = with_cx(WHAT, &Document::default(), |cx| scx_make::loft::loft(&read, &Loft::new(), cx).map_err(|e| words::refused(&e)))?;
    named(made, Vec::new(), &given)
}

/// The sections' outlines, where none has a hole.
fn outlines(sections: &[(Plane, Region2)]) -> Result<Vec<(&Plane, &Loop2)>, BackendError> {
    if sections.iter().any(|(_, region)| !region.holes.is_empty()) {
        return Err(not_asked(WHAT, "a section has holes"));
    }
    Ok(sections.iter().map(|(plane, region)| (plane, &region.outer)).collect())
}

/// Refuses sections that scx and solidcore space each in its own way: three or more with curves.
fn spaced_alike(sections: &[(&Plane, &Loop2)]) -> Result<(), BackendError> {
    if sections.len() > 2 && sections.iter().any(|(_, lp)| lp.segs.iter().any(|s| !matches!(s, Seg2::Line { .. }))) {
        return Err(not_asked(WHAT, "scx spaces three or more sections with curves in another way"));
    }
    Ok(())
}

/// The loft from the loop `lp` on `plane` to `apex`, along `rails` if any.
///
/// # Errors
/// As [`through`].
pub(crate) fn to_point(plane: &Plane, lp: &Loop2, apex: Vec3, rails: &[Vec<Vec3>], how: RailFit) -> Result<ScxBody, BackendError> {
    let given = [(plane, lp)];
    let read = [section(plane, lp)?];
    let (made, notes) = if rails.is_empty() {
        let build = |cx: &mut Cx<'_>| scx_make::loft::loft_to_point(&read, point(apex), LoftEnd::Free, cx).map_err(|e| words::refused(&e));
        (with_cx(WHAT, &Document::default(), build)?, Vec::new())
    } else {
        let rails = guides(&given, rails)?;
        along_rails(&given, |within, cx| scx_make::loft::loft_rails_to_point_by(&read, point(apex), &rails, fit(how), within, rules(how), cx))?
    };
    named(made, notes, &given)
}

/// The loft from the loop `lp` on `plane` closing in a dome at `apex`.
///
/// # Errors
/// As [`through`].
pub(crate) fn to_dome(plane: &Plane, lp: &Loop2, apex: Vec3) -> Result<ScxBody, BackendError> {
    let read = section(plane, lp)?;
    let made =
        with_cx(WHAT, &Document::default(), |cx| scx_make::loft::loft_to_point_tangent(&read, point(apex), cx).map_err(|e| words::refused(&e)))?;
    named(made, Vec::new(), &[(plane, lp)])
}

fn section(plane: &Plane, lp: &Loop2) -> Result<Section, BackendError> {
    let segments = lp.segs.iter().map(segment).collect::<Result<_, _>>()?;
    Ok(Section::new(frame(plane.origin, plane.normal(), plane.x)?, segments))
}

/// A design saved with leaning stations keeps them.
fn rules(how: RailFit) -> LoftRules {
    LoftRules::new().with_leaning_stations(how == RailFit::LeaningWarp)
}

/// The guide rails as scx's, each running away from the first section. Two are not asked of it: where they
/// turn round the loft a stretch draws it in between them, and where they pass each other a scale turns it
/// over, both without a word.
fn guides(sections: &[(&Plane, &Loop2)], rails: &[Vec<Vec3>]) -> Result<Vec<NurbsCurve<3>>, BackendError> {
    if rails.len() > 1 {
        return Err(not_asked(WHAT, "scx doesn't say where two guide rails that turn or pass each other draw the loft in"));
    }
    let first = sections.first().map(|(plane, _)| *plane);
    let off = |p: &Vec3| first.map_or(0.0, |plane| plane.height(*p).abs());
    rails
        .iter()
        .map(|rail| match (rail.first(), rail.last()) {
            (Some(a), Some(b)) if off(b) < off(a) => rail_curve(WHAT, &rail.iter().rev().copied().collect::<Vec<_>>()),
            _ => rail_curve(WHAT, rail),
        })
        .collect()
}

/// Whether `rail` is anything but straight.
fn bends(rail: &[Vec3]) -> bool {
    let chord = |w: &[Vec3]| match *w {
        [a, b] if a != b => Some(PathSpan::Line { a, b }),
        _ => None,
    };
    let chords: Vec<PathSpan> = rail.windows(2).filter_map(chord).collect();
    corner(&chords, SMOOTH)
}

/// The polyline through `points` as a curve of degree 1, by its length.
pub(crate) fn rail_curve(what: &str, points: &[Vec3]) -> Result<NurbsCurve<3>, BackendError> {
    let mut at = vec![0.0];
    let mut total = 0.0;
    for w in points.windows(2) {
        if let [a, b] = w {
            total += a.dist(*b);
            at.push(total);
        }
    }
    if !(total > 0.0 && total.is_finite()) {
        return Err(invalid("a guide rail has no length"));
    }
    let knots = std::iter::once(0.0).chain(at.iter().map(|t| t / total)).chain([1.0]).collect();
    let knots = KnotVector::new(1, knots).map_err(|e| invalid(format!("scx {what}: a guide rail: {e}")))?;
    NurbsCurve::new(knots, points.iter().map(|p| [p.x, p.y, p.z]).collect(), None).map_err(|e| invalid(format!("scx {what}: a guide rail: {e}")))
}

/// The diagonal of the box of the sections' control points, a whole circle's for an arc: how
/// solidcore sizes a loft.
fn size(sections: &[(&Plane, &Loop2)]) -> f64 {
    let mut points = Vec::new();
    for (plane, lp) in sections {
        for s in &lp.segs {
            let of: Vec<Vec2> = match *s {
                Seg2::Line { a, b } => vec![a, b],
                Seg2::Arc { center, radius, .. } => {
                    let r = Vec2::new(radius, radius);
                    vec![center - r, center + r]
                }
                Seg2::Cubic { p0, p1, p2, p3 } => vec![p0, p1, p2, p3],
                Seg2::Conic { a, apex, b, .. } => vec![a, apex, b],
                Seg2::Bezier { n, p } => p.iter().take(usize::from(n) + 1).copied().collect(),
            };
            points.extend(of.into_iter().map(|p| plane.to_world(p)));
        }
    }
    let Some(&first) = points.first() else { return 0.0 };
    let (low, high) = points.iter().fold((first, first), |(low, high), p| (low.min(*p), high.max(*p)));
    low.dist(high)
}

/// `build` within [`NEAR_RAIL`] of the rails, or, where scx can't keep that near, within
/// [`RAIL_REACH`] of the loft's size, with a note of how near it stays.
fn along_rails(
    sections: &[(&Plane, &Loop2)],
    build: impl Fn(Accuracy, &mut Cx<'_>) -> Result<Made<LoftFaces>, MakeError>,
) -> Result<(Made<LoftFaces>, Vec<Note>), BackendError> {
    // Each try is a call of its own, with the whole budget.
    let within = |mm: f64| {
        let within = Accuracy::new(Length::from_mm(mm)).ok_or_else(|| invalid("a section of the loft is not finite"))?;
        with_cx(WHAT, &Document::default(), |cx| Ok(build(within, cx)))
    };
    let reach = (size(sections) * RAIL_REACH).max(Document::default().resolution().zone().mm());
    let near = reach.min(NEAR_RAIL);
    match within(near)? {
        Ok(made) => Ok((made, Vec::new())),
        Err(e) if near < reach && too_near(&e) => {
            let made = within(reach)?.map_err(|e| words::refused(&e))?;
            let off = off_rails(&made.faces.certificate, reach);
            let text = format!("the loft stays within {} mm of its guide rails, not nearer", trimmed_mm(off));
            Ok((made, if off > near { vec![Note { text, at: Vec::new() }] } else { Vec::new() }))
        }
        Err(e) => Err(words::refused(&e)),
    }
}

/// Whether scx refused a loft only for how near its rails it was asked to stay.
fn too_near(e: &MakeError) -> bool {
    use LoftRefusal as R;
    let MakeError::Loft(LoftError::Refused(why)) = e else { return false };
    matches!(
        why,
        R::OffSection { .. }
            | R::OffApex { .. }
            | R::RailPastStationCap { .. }
            | R::BendPastStationCap { .. }
            | R::StationsTogether { .. }
            | R::StepAtCorner { .. }
    )
}

/// How far a loft built within `reach` was proved to be from its rails at most.
fn off_rails(proved: &LoftCertificate, reach: f64) -> f64 {
    let spans = proved.spans.iter().map(|s| match s.bound {
        SpanBound::Bounded(off) => off.mm(),
        SpanBound::Unbounded => reach,
    });
    spans.chain(proved.held.iter().map(|h| h.moved)).reduce(f64::max).unwrap_or(reach)
}

/// The loft `made` of `sections`, its faces named.
fn named(made: Made<LoftFaces>, mut notes: Vec<Note>, sections: &[(&Plane, &Loop2)]) -> Result<ScxBody, BackendError> {
    let faces = &made.faces;
    let mut roles: Vec<(FaceId, FaceOrigin)> = Vec::new();
    roles.extend(faces.start.map(|f| cap(f, false)));
    roles.extend(faces.end.map(|f| cap(f, true)));
    if faces.sources.len() != sections.len() {
        return Err(fault(WHAT, format_args!("the walls are told by {} sections of {}", faces.sources.len(), sections.len())));
    }
    let mut before = 0;
    for (on, (_, lp)) in faces.sources.iter().zip(sections) {
        for (&wall, from) in faces.walls.iter().zip(on) {
            roles.extend(from.iter().map(|s| side(wall, before + s)));
        }
        before += lp.segs.len();
    }
    solid(WHAT, &made.body)?;
    notes.extend(warned::notes(WHAT, &made.warnings(), &made.body, &[], words::said)?);
    Ok(ScxBody::from_nothing(made.body, &roles)?.with_notes(notes))
}
