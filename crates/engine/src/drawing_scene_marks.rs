//! Manual centre marks, lines and pitch circles on a sheet. References are resolved from the current
//! model; a lost reference has no strokes and remains inspectable through its command.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_record::Vec2;
use solidcraft_doc::drawing::Drawing;
use solidcraft_geom::drawing_centre_mark;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::{Dashes, Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;

use super::CMD;
use crate::params::bad;
use crate::{Result, Session};

// Paper millimetres, independent of view scale. A future drawing style owns these choices.
const WIDTH_MM: f64 = 0.18;

/// One annotation and either its view-local paper group or the reason it has no group.
#[derive(Clone, Debug)]
pub(super) struct Mark {
    pub object: u64,
    pub view: u64,
    pub kind: ObjectKind,
    pub group: Option<Group>,
    pub why: Option<String>,
}

fn missing(status: solidcraft_doc::drawing::dimension::Status) -> String {
    use solidcraft_doc::drawing::dimension::Status;
    match status {
        Status::Failed(why) | Status::Lost(why, _) | Status::Unmeasurable(why) => why,
        Status::Ambiguous(_) => "its reference is ambiguous".into(),
        Status::Suppressed => "its reference is suppressed".into(),
        _ => "its reference has no drawable geometry".into(),
    }
}

pub(super) fn groups(s: &Session, drawing: &Drawing, frames: &BTreeMap<u64, (ViewFrame, Vec2)>) -> Vec<Mark> {
    let view_ids: BTreeSet<_> = frames.keys().copied().collect();
    let marks: Vec<_> = drawing.centre_marks.iter().filter(|mark| view_ids.contains(&mark.view)).collect();
    let lines: Vec<_> = drawing.centre_lines.iter().filter(|line| view_ids.contains(&line.view)).collect();
    let circles: Vec<_> = drawing.centre_circles.iter().filter(|circle| view_ids.contains(&circle.view)).collect();
    if marks.is_empty() && lines.is_empty() && circles.is_empty() {
        return Vec::new();
    }
    let wanted: Vec<_> = marks.iter().map(|mark| mark.id).collect();
    let resolved = s.doc.resolve_centre_marks(&s.model, drawing, &wanted);
    let wanted_lines: Vec<_> = lines.iter().map(|line| line.id).collect();
    let resolved_lines = s.doc.resolve_centre_lines(&s.model, drawing, &wanted_lines);
    let mut groups = Vec::new();
    for (i, mark) in marks.into_iter().enumerate() {
        let result = if let Some(apart) = crate::drawing_view::unsupported_centre_view(drawing, mark.view) {
            Err(format!("centre annotations on {apart} are not supported yet"))
        } else {
            match (frames.get(&mark.view), &resolved) {
                (Some((frame, at)), Ok(found)) => match found.get(i) {
                    Some(found) => match (found.centre, found.radius_mm) {
                        (Some(centre), Some(radius)) => {
                            group(mark.id, frame.to_paper(centre) + *at, radius * frame.scale().factor(), mark.overshoot_mm)
                                .map_err(|e| e.to_string())
                        }
                        _ => Err(missing(found.status.clone())),
                    },
                    None => Err("centre mark resolution returned no result".into()),
                },
                (_, Err(e)) => Err(e.to_string()),
                _ => Err("its view has no frame".into()),
            }
        };
        let (group, why) = match result {
            Ok(group) => (Some(group), None),
            Err(why) => (None, Some(why)),
        };
        groups.push(Mark { object: mark.id, view: mark.view, kind: ObjectKind::CentreMark, group, why });
    }
    for (i, line) in lines.into_iter().enumerate() {
        let result = if let Some(apart) = crate::drawing_view::unsupported_centre_view(drawing, line.view) {
            Err(format!("centre annotations on {apart} are not supported yet"))
        } else {
            match (frames.get(&line.view), &resolved_lines) {
                (Some((frame, at)), Ok(found)) => match found.get(i) {
                    Some(found) => match found.points {
                        Some(points) => {
                            drawing_centre_mark::centre_line(frame.to_paper(points[0]) + *at, frame.to_paper(points[1]) + *at, line.overshoot_mm)
                                .map(|segment| Group { object: line.id, kind: ObjectKind::CentreLine, items: vec![stroke(segment)] })
                                .map_err(|e| e.to_string())
                        }
                        None => Err(missing(found.status.clone())),
                    },
                    None => Err("centre line resolution returned no result".into()),
                },
                (_, Err(e)) => Err(e.to_string()),
                _ => Err("its view has no frame".into()),
            }
        };
        let (group, why) = match result {
            Ok(group) => (Some(group), None),
            Err(why) => (None, Some(why)),
        };
        groups.push(Mark { object: line.id, view: line.view, kind: ObjectKind::CentreLine, group, why });
    }
    let wanted_circles: Vec<_> = circles.iter().map(|circle| circle.id).collect();
    let resolved_circles = s.doc.resolve_centre_circles(&s.model, drawing, &wanted_circles);
    for (i, circle) in circles.into_iter().enumerate() {
        let result = if let Some(apart) = crate::drawing_view::unsupported_centre_view(drawing, circle.view) {
            Err(format!("centre annotations on {apart} are not supported yet"))
        } else {
            match (frames.get(&circle.view), &resolved_circles) {
                (Some((frame, at)), Ok(found)) => match found.get(i) {
                    Some(found) => match &found.circle {
                        Some(round) => {
                            let paper = |p| frame.to_paper(p) + *at;
                            let scale = frame.scale().factor();
                            let holes: Vec<_> = round.holes.iter().map(|(centre, radius)| (paper(*centre), radius * scale)).collect();
                            circle_group(circle.id, paper(round.centre), round.radius_mm * scale, &holes, circle.overshoot_mm)
                                .map_err(|e| e.to_string())
                        }
                        None => Err(missing(found.status.clone())),
                    },
                    None => Err("centre circle resolution returned no result".into()),
                },
                (_, Err(e)) => Err(e.to_string()),
                _ => Err("its view has no frame".into()),
            }
        };
        let (group, why) = match result {
            Ok(group) => (Some(group), None),
            Err(why) => (None, Some(why)),
        };
        groups.push(Mark { object: circle.id, view: circle.view, kind: ObjectKind::CentreLine, group, why });
    }
    groups
}

/// Saved annotations on a view without a drawable frame are omitted with a reason.
pub(super) fn unframed(drawing: &Drawing, view: u64) -> Vec<Mark> {
    let why = crate::drawing_view::unsupported_centre_view(drawing, view)
        .map_or_else(|| "its view has no frame".to_string(), |apart| format!("centre annotations on {apart} are not supported yet"));
    drawing
        .centre_marks
        .iter()
        .filter(|mark| mark.view == view)
        .map(|mark| Mark { object: mark.id, view, kind: ObjectKind::CentreMark, group: None, why: Some(why.clone()) })
        .chain(drawing.centre_lines.iter().filter(|line| line.view == view).map(|line| Mark {
            object: line.id,
            view,
            kind: ObjectKind::CentreLine,
            group: None,
            why: Some(why.clone()),
        }))
        .chain(drawing.centre_circles.iter().filter(|circle| circle.view == view).map(|circle| Mark {
            object: circle.id,
            view,
            kind: ObjectKind::CentreLine,
            group: None,
            why: Some(why.clone()),
        }))
        .collect()
}

/// The common paper construction for manual marks and later automatic marks.
pub(super) fn group(id: u64, centre: Vec2, radius: f64, overshoot: f64) -> Result<Group> {
    let lines = drawing_centre_mark::strokes(centre, radius, overshoot).map_err(|e| bad(CMD, e.to_string()))?;
    let items = lines.into_iter().map(stroke).collect();
    Ok(Group { object: id, kind: ObjectKind::CentreMark, items })
}

/// A pitch circle on paper: the circle through the holes' centres, started at the first hole, and a
/// radial line through each hole that runs `overshoot` past it. Points and radii are paper mm.
fn circle_group(id: u64, centre: Vec2, radius: f64, holes: &[(Vec2, f64)], overshoot: f64) -> Result<Group> {
    let first = holes.first().ok_or_else(|| bad(CMD, "a centre circle has no holes"))?.0;
    let round = solidcore_record::Seg2::Arc { center: centre, radius, start: (first - centre).angle(), sweep: std::f64::consts::TAU };
    let mut items = vec![Item::Stroke { path: vec![round], closed: true, width_mm: WIDTH_MM, pattern: Some(chain(0.0)) }];
    for (at, hole) in holes {
        let out = (*at - centre).normalized().ok_or_else(|| bad(CMD, "a hole of a centre circle sits at its centre"))? * *hole;
        let line = drawing_centre_mark::centre_line(*at - out, *at + out, overshoot).map_err(|e| bad(CMD, e.to_string()))?;
        items.push(stroke(line));
    }
    Ok(Group { object: id, kind: ObjectKind::CentreLine, items })
}

fn stroke(line: solidcore_record::Seg2) -> Item {
    let (a, b) = (line.start(), line.end());
    let length = solidcraft_kernel::services::paper_gaps::straight_length([a.x, a.y], [b.x, b.y]);
    Item::Stroke { path: vec![line], closed: false, width_mm: WIDTH_MM, pattern: Some(chain(length / 2.0)) }
}

/// The chain line's dashes, with the middle of a long dash `at` millimetres along the path.
fn chain(at: f64) -> Dashes {
    let long = 3.6;
    let lengths_mm = vec![long, 0.54, 0.18, 0.54];
    let period: f64 = lengths_mm.iter().sum();
    Dashes { lengths_mm, phase_mm: (long / 2.0 - at).rem_euclid(period) }
}

/// Apply the same sheet obstacles to manual and automatic centre strokes at assembly time.
pub(super) fn cut_gaps(mut group: Group, obstacles: &drawing_centre_mark::GapObstacles) -> std::result::Result<Group, String> {
    let mut items = Vec::new();
    for item in group.items {
        match item {
            Item::Stroke { path, closed: false, width_mm, pattern: Some(pattern) } if path.len() == 1 => {
                if let Some(solidcore_record::Seg2::Line { a, b }) = path.first().copied() {
                    let pieces = drawing_centre_mark::gaps(a, b, obstacles, 1.0).map_err(|e| e.to_string())?;
                    let period: f64 = pattern.lengths_mm.iter().sum();
                    for (piece, from) in pieces {
                        items.push(Item::Stroke {
                            path: vec![piece],
                            closed: false,
                            width_mm,
                            pattern: Some(Dashes { lengths_mm: pattern.lengths_mm.clone(), phase_mm: (pattern.phase_mm + from).rem_euclid(period) }),
                        });
                    }
                } else {
                    items.push(Item::Stroke { path, closed: false, width_mm, pattern: Some(pattern) });
                }
            }
            other => items.push(other),
        }
    }
    group.items = items;
    Ok(group)
}
