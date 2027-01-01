//! `annotation.zone.check` (#36630): whether points measured on a flat face lie within the tolerance
//! a feature control frame on the model asks for, for the tolerances `annotation.zone` describes.
//!
//! The width is the least that a zone with every point in it can have, where the zone turns and
//! moves only by what the datums leave free ([`cad_geom::least_width`]). A best-fit plane can give a
//! larger one. The datums are the model's own faces, so the points have to be aligned to them
//! already.
//!
//! A verdict is only given where it can be shown: the points are on the face and in every part of
//! it, and neither their uncertainty nor the search leaves the limit open. Otherwise the reply says
//! what is missing, with the width as far as it is known.

use cad_geom::least_width::{Facing, LeastWidth, NoWidth, least_width};
use cad_geom::vector::{distance_along, dot};
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::annotations::{FlatnessCheck, MAX_FLATNESS_CHECKS, ModelControls, ModelFrame, validate_filters};
use solidcraft_doc::measured_face::MeasuredFace;
use solidcraft_geom::gdt::Characteristic;

use super::CommandSpec;
use super::annotation_zone::{NoZone, Place, ZoneParts, letters};
use crate::params::bad;
use crate::schema::annotation_zone::ZoneFreedom;
use crate::schema::annotation_zone_check::{FoundPlane, ZoneCheckParams, ZoneCheckResult, ZoneCoverage, ZonePoint, ZoneVerdict};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CHECK: &str = "annotation.zone.check";
const SAVE: &str = "annotation.zone.save_check";
const CONTRACT: TypedContract<ZoneCheckParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CHECK, "Check Points in Tolerance Zone", crate::checked!("annotation.zone.check", check))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<ZoneCheckResult>)
    .params("frame: id; points: [[x, y, z]] measured on the frame's face, in mm in the design's frame, already aligned to the part's datums as the model has them (at most 100000); occurrence?: [occurrence ids from the top down] the placement of the frame's component they were measured on (default: where the frame's face stands); applied_filters?: filters applied before measurement points were supplied, as annotation.frame.add takes them; point_uncertainty_mm? (0 to 1000: how far a point can be from the place it stands for, any way; default: the points count as exact) → {frame, verdict: fits|does_not_fit|undecided, reason?, why?, datums, held, free, tolerance_mm, width_mm, width_at_least_mm?, middle: {point, normal}, points, coverage: {parts, measured, empty: [a place on the face in each part without a point]}, worst: [{index, point, deviation_mm}] (up to 10, from the middle plane, positive out of the material)}. width_mm is the least width of a zone with every point in it that keeps what the datums hold (held) and turns and moves only by what they leave free: for flatness any way, for perpendicularity and angularity to one datum about that datum's normal. It fits up to and including the tolerance. For the zones annotation.zone describes. undecided is never a guess, its reason is one of: the status of annotation.zone when it has no zone, filter_mismatch (the declared filters differ from the frame), too_few_points (fewer than 4, or all on one line), off_the_face (a point is farther than 1 mm and 10 times the tolerance from the face), not_along_the_face (the points are too narrow a strip), missing_sector (a part of the face, of 3 by 3, has no point), uncertainty (it covers the limit), not_settled (the search stopped with the limit between its bounds, or the coordinates have too few digits to tell). Read-only."),
    CommandSpec::new(SAVE, "Save Flatness Check", crate::checked!("annotation.zone.save_check", save_check))
        .icon("inspect")
        .contract(&CONTRACT)
        .output(output_schema_for::<ZoneCheckResult>)
        .params("frame, points, applied_filters?, occurrence?, point_uncertainty_mm? as annotation.zone.check → the same result. Saves a decided flatness check on the frame's own face and placement. Up to 100 per frame. One undo step."),
];

/// The fewest points a plane can be checked with: any three lie on one.
const FEWEST_POINTS: usize = 4;
/// How far from the face a point may be, in mm, and as so many times the tolerance, whichever is
/// more. Farther off it was measured elsewhere, or in another unit or place.
const OFF_THE_FACE_MM: f64 = 1.0;
const OFF_THE_FACE_TOLERANCES: f64 = 10.0;
/// The least cosine of the angle between the zone found and the face: 45°.
const ALONG_THE_FACE: f64 = std::f64::consts::FRAC_1_SQRT_2;
/// How closely the least width is searched for, as a share of the tolerance.
const ACCURACY: f64 = 1e-9;
/// A share of the tolerance that is next to nothing of it. A width over the limit by no more than
/// rounding can have put it there is on the limit while that is less than this share.
const NEXT_TO_NOTHING: f64 = 1e-6;
/// How many of the worst points are listed.
const WORST: usize = 10;
/// The most threads the points are measured on, and how many points one measures before it looks
/// whether the check was stopped.
const THREADS: usize = 16;
const MEASURED_AT_ONCE: usize = 1000;

/// Why a check ends without a verdict.
enum NoVerdict {
    Undecided(NoZone),
    Cancelled,
}

impl From<NoZone> for NoVerdict {
    fn from(none: NoZone) -> NoVerdict {
        NoVerdict::Undecided(none)
    }
}

fn undecided(status: &'static str, why: String) -> NoVerdict {
    NoVerdict::Undecided(NoZone { status, why })
}

fn cancelled() -> bool {
    solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) || solidcraft_kernel::watch::cancelled()
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ZoneCheckParams = crate::schema::read(CHECK, p)?;
    serde_json::to_value(evaluate(s, CHECK, &request)?).map_err(EngineError::from)
}

/// Save only a verdict computed here. The ordinary point check stays read-only.
fn save_check(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ZoneCheckParams = crate::schema::read(SAVE, p)?;
    let id = request.frame;
    let (plane, frame) = s.doc.annotations.frame(id).ok_or_else(|| bad(SAVE, format!("no feature control frame {id}")))?;
    let ModelControls::Face { face, .. } = &frame.controls else {
        return Err(bad(SAVE, "a saved flatness check needs a face"));
    };
    if frame.characteristic != Characteristic::Flatness || request.occurrence.as_ref().is_some_and(|path| path.0 != face.path) {
        return Err(bad(SAVE, "save a flatness check on the frame's own face and placement"));
    }
    if frame.checks.len() >= MAX_FLATNESS_CHECKS {
        return Err(bad(SAVE, format!("frame {id} already has {MAX_FLATNESS_CHECKS} saved checks")));
    }
    let reply = evaluate(s, SAVE, &request)?;
    let Some(width_mm) = reply.width_mm.filter(|_| reply.verdict != ZoneVerdict::Undecided) else {
        return Err(bad(SAVE, format!("frame {id}: {}", reply.why.as_deref().unwrap_or("the check has no verdict"))));
    };
    let saved = FlatnessCheck {
        face: face.clone(),
        standard: s.doc.annotations.standard_in_use(plane.component, &s.doc.units),
        tolerance_mm: reply.tolerance_mm,
        filters: frame.filters.clone(),
        points: reply.points,
        point_uncertainty_mm: reply.point_uncertainty_mm.unwrap_or_default(),
        width_mm,
        fits: reply.verdict == ZoneVerdict::Fits,
    };
    let result = serde_json::to_value(reply)?;
    let plane_id = plane.id;
    let slot = s
        .doc_mut()
        .annotations
        .plane_mut(plane_id)
        .and_then(|p| p.frames.iter_mut().find(|f| f.id == id))
        .ok_or_else(|| bad(SAVE, format!("no feature control frame {id}")))?;
    slot.checks.push(saved);
    Ok(result)
}

fn evaluate(s: &Session, cmd: &'static str, request: &ZoneCheckParams) -> Result<ZoneCheckResult> {
    validate_filters(&request.applied_filters).map_err(|e| bad(cmd, e.to_string()))?;
    let doc = s.design_document();
    let (frame, place) = Place::of_frame(cmd, &doc, &s.model, request.frame, request.occurrence.as_ref())?;
    let points: Vec<Vec3> = request.points.iter().map(|p| p.0).collect();
    let mut reply = ZoneCheckResult {
        frame: request.frame,
        verdict: ZoneVerdict::Undecided,
        reason: None,
        why: None,
        datums: letters(frame),
        held: None,
        free: None,
        tolerance_mm: frame.zone.value_mm,
        width_mm: None,
        width_at_least_mm: None,
        middle: None,
        points: points.len(),
        point_uncertainty_mm: request.point_uncertainty_mm,
        coverage: None,
        worst: Vec::new(),
    };
    if !frame.matches_filters(&request.applied_filters) {
        reply.reason = Some("filter_mismatch".into());
        reply.why = Some(format!("the filters applied to these points do not match frame {}", frame.id));
        return Ok(reply);
    }
    match judge(&place, frame, &points, &mut reply) {
        Ok(verdict) => reply.verdict = verdict,
        Err(NoVerdict::Undecided(NoZone { status, why })) => (reply.reason, reply.why) = (Some(status.into()), Some(why)),
        Err(NoVerdict::Cancelled) => return Err(EngineError::Cancelled(cmd.into())),
    }
    Ok(reply)
}

/// The verdict on `points`, with what it rests on noted in `reply` as far as it is known.
fn judge(place: &Place, frame: &ModelFrame, points: &[Vec3], reply: &mut ZoneCheckResult) -> std::result::Result<ZoneVerdict, NoVerdict> {
    let parts = place.parts(frame)?;
    (reply.held, reply.free) = (Some(parts.held.clone()), Some(parts.free.clone()));
    if points.len() < FEWEST_POINTS {
        return Err(undecided("too_few_points", format!("a flat face needs at least {FEWEST_POINTS} points, as any three lie on one plane")));
    }
    let coverage = on_the_face(place, &parts, points, reply.tolerance_mm)?;
    let missing = (coverage.empty.len(), coverage.parts);
    reply.coverage = Some(coverage);

    let accuracy = ACCURACY * reply.tolerance_mm;
    let found = narrowest(&parts, points, accuracy)?;
    reply.width_mm = Some(found.width);
    reply.width_at_least_mm = (found.width - found.at_least > accuracy.max(found.rounding)).then_some(found.at_least);
    // `+ 0.0` turns a negative zero into a plain one.
    reply.middle = Some(FoundPlane { point: found.middle.map(|c| c + 0.0), normal: found.normal.map(|c| c + 0.0) });
    reply.worst = worst(points, &found);
    if cancelled() {
        return Err(NoVerdict::Cancelled);
    }

    if missing.0 > 0 {
        return Err(undecided(
            "missing_sector",
            format!("no point in {} of the {} parts of the face, and it may be off there", missing.0, missing.1),
        ));
    }
    let (limit, uncertainty) = (reply.tolerance_mm, reply.point_uncertainty_mm.unwrap_or(0.0));
    let open = 2.0 * uncertainty;
    if let Some(verdict) = verdict(&found, open, limit) {
        return Ok(verdict);
    }
    let (least, most) = (found.at_least - open - found.rounding, found.width + open + found.rounding);
    let between = format!("the width is between {} and {} mm, and the limit of {limit} mm lies in that", mm(least.max(0.0)), mm(most));
    Err(if verdict(&found, 0.0, limit).is_some() {
        undecided("uncertainty", format!("with points up to {} mm off {between}", mm(uncertainty)))
    } else if reply.width_at_least_mm.is_some() {
        undecided("not_settled", format!("the search for the least width stopped at its limit: {between}"))
    } else {
        undecided("not_settled", format!("the points' coordinates have too few digits to tell: {between}"))
    })
}

/// Whether the width `found`, which can be up to `open` more or less, is within `limit`; `None` when
/// that can't be told.
fn verdict(found: &LeastWidth, open: f64, limit: f64) -> Option<ZoneVerdict> {
    let (least, most, rounding) = (found.at_least - open, found.width + open, found.rounding);
    let on_the_limit = most - rounding <= limit && rounding <= NEXT_TO_NOTHING * limit;
    if most + rounding <= limit || on_the_limit { Some(ZoneVerdict::Fits) } else { (least - rounding > limit).then_some(ZoneVerdict::DoesNotFit) }
}

/// That every one of `points` is on the face or near it, and which parts of the face have one.
fn on_the_face(place: &Place, parts: &ZoneParts, points: &[Vec3], tolerance_mm: f64) -> std::result::Result<ZoneCoverage, NoVerdict> {
    let unmeasured = |what: String, why: &str| if cancelled() { NoVerdict::Cancelled } else { undecided("unmeasurable", format!("{what}: {why}")) };
    let face = MeasuredFace::new(place.model, &parts.own).map_err(|e| unmeasured("the frame's face".into(), &e.to_string()))?;
    let sets: Vec<&[Vec3]> = points.chunks(MEASURED_AT_ONCE).collect();
    let nearest = solidcraft_kernel::map_on_threads(&sets, THREADS, |set| if cancelled() { Ok(Vec::new()) } else { face.nearest(set) });
    if cancelled() {
        return Err(NoVerdict::Cancelled);
    }

    let mut found = Vec::with_capacity(points.len());
    for set in nearest {
        let set = set.ok_or_else(|| unmeasured("the points".into(), "their distance to the face can't be told"))?;
        found.extend(set.map_err(|e| unmeasured("the points".into(), &e.to_string()))?);
    }

    let near = OFF_THE_FACE_MM.max(OFF_THE_FACE_TOLERANCES * tolerance_mm);
    let mut measured = vec![false; face.places().len()];
    let (mut off, mut farthest) = (0, (0, 0.0));
    for (i, found) in found.into_iter().enumerate() {
        let (distance, part) = found.ok_or_else(|| unmeasured(format!("point {i}"), "its distance to the face can't be told"))?;
        if distance > near {
            off += 1;
            if distance > farthest.1 {
                farthest = (i, distance);
            }
        } else if let Some(has) = measured.get_mut(part) {
            *has = true;
        }
    }
    if off > 0 {
        let (i, distance) = farthest;
        return Err(undecided(
            "off_the_face",
            format!(
                "farther than {} mm from the face: {off} of {} points, point {i} the farthest at {} mm. The points may be of another face, in another unit or not aligned to the part",
                mm(near),
                points.len(),
                mm(distance)
            ),
        ));
    }
    let reached = || face.places().iter().zip(&measured).filter_map(|(at, has)| at.map(|at| (at, *has)));
    Ok(ZoneCoverage {
        parts: reached().count(),
        measured: reached().filter(|(_, has)| *has).count(),
        empty: reached().filter(|(_, has)| !has).map(|(at, _)| at.into()).collect(),
    })
}

/// The narrowest zone the datums allow with every one of `points` in it, to within `accuracy`.
fn narrowest(parts: &ZoneParts, points: &[Vec3], accuracy: f64) -> std::result::Result<LeastWidth, NoVerdict> {
    let points: Vec<[f64; 3]> = points.iter().map(|&p| p.into()).collect();
    let found = least_width(&points, parts.own.middle.into(), parts.normal, facing(parts), accuracy, cancelled).map_err(|none| match none {
        NoWidth::Stopped => NoVerdict::Cancelled,
        NoWidth::OnOneLine => undecided("too_few_points", "the points all lie on one line, and planes facing many ways hold them".into()),
        NoWidth::NoPoints | NoWidth::NoDirection => undecided("unmeasurable", "the way the zone faces can't be told".into()),
    })?;
    if dot(found.normal, parts.own.normal.into()) < ALONG_THE_FACE {
        let why = "the narrowest zone of these points doesn't lie along the face: they are too narrow a strip";
        return Err(undecided("not_along_the_face", why.into()));
    }
    Ok(found)
}

/// How the zone may turn from the way it faces on the model.
fn facing(parts: &ZoneParts) -> Facing {
    match parts.datums.first() {
        None => Facing::Any,
        Some(first) if parts.free.contains(&ZoneFreedom::Turn) => Facing::About(first.face.normal.into()),
        Some(_) => Facing::Held,
    }
}

/// The points farthest from the middle of the zone `found`, the farthest first, equally far ones by
/// index.
fn worst(points: &[Vec3], found: &LeastWidth) -> Vec<ZonePoint> {
    let place = |(index, &p): (usize, &Vec3)| {
        let point = p.into();
        ZonePoint { index, point, deviation_mm: distance_along(point, found.middle, found.normal) + 0.0 }
    };
    let mut worst: Vec<ZonePoint> = points.iter().enumerate().map(place).collect();
    worst.sort_by(|a, b| b.deviation_mm.abs().total_cmp(&a.deviation_mm.abs()).then(a.index.cmp(&b.index)));
    worst.truncate(WORST);
    worst
}

/// A length for a reason, to seven digits however small it is.
fn mm(value: f64) -> f64 {
    format!("{value:.6e}").parse().unwrap_or(value)
}
