//! Manual centre marks, lines and pitch circles on a sheet. References are resolved from the current
//! model; a lost reference has no strokes and remains inspectable through its command.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_record::Vec2;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::auto_marks::{CircularEdge, MAX_GROUP_EDGES, MarkCandidate, circular_edges, group_candidates, resolve_exclusions};
use solidcraft_doc::drawing::view::ResolvedView;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::{Dashes, Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::drawing_centre_mark;

use super::CMD;
use crate::drawing_view::{self, ShownSet, Unmeasured};
use crate::params::bad;
use crate::{Result, Session};

// Paper millimetres, independent of view scale. A future drawing style owns these choices.
const WIDTH_MM: f64 = 0.18;
const AUTO_OVERSHOOT_MM: f64 = 2.0;
fn apart_why(apart: &str) -> String {
    format!("not supported yet: automatic centre marks on {apart}")
}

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

pub(super) fn groups(
    s: &Session,
    drawing: &Drawing,
    frames: &BTreeMap<u64, (ViewFrame, Vec2)>,
    shown: Option<&std::result::Result<ShownSet, Unmeasured>>,
) -> Vec<Mark> {
    let view_ids: BTreeSet<_> = frames.keys().copied().collect();
    let marks: Vec<_> = drawing.centre_marks.iter().filter(|mark| view_ids.contains(&mark.view)).collect();
    let lines: Vec<_> = drawing.centre_lines.iter().filter(|line| view_ids.contains(&line.view)).collect();
    let circles: Vec<_> = drawing.centre_circles.iter().filter(|circle| view_ids.contains(&circle.view)).collect();
    if marks.is_empty()
        && lines.is_empty()
        && circles.is_empty()
        && !view_ids.iter().any(|id| drawing.view(*id).is_some_and(|view| view.centre_marks.is_some()))
    {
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
    for (id, (frame, at)) in frames {
        let Some(view) = drawing.view(*id) else { continue };
        if crate::drawing_view::no_model_edges(view).is_some() {
            continue;
        }
        let Some(rule) = view.centre_marks.as_ref() else { continue };
        let result = (|| -> Result<Vec<Mark>> {
            let view = drawing.resolve_view(*id).map_err(|e| bad(CMD, e.to_string()))?;
            // A saved rule cannot scan a view that draws its parts in another configuration or placement.
            if let Some(apart) = crate::drawing_view::unsupported_centre_view(drawing, *id) {
                return Err(bad(CMD, apart_why(apart)));
            }
            let shown = match shown {
                None | Some(Err(Unmeasured::NoBodies)) => return Ok(Vec::new()),
                Some(Ok(shown)) => shown,
                Some(Err(why)) => return Err(bad(CMD, format!("cannot scan shown bodies: {}", why.name()))),
            };
            let (edges, candidates) = scan(&shown.of_view(&drawing_view::DrawnView::new(s, view.clone())), &view)?;
            let resolved = resolve_exclusions(&s.doc, &s.model, &rule.exclude).map_err(|e| bad(CMD, e.to_string()))?;
            let by_index: BTreeMap<_, _> = edges
                .iter()
                .map(|edge| ((edge.edge.body.clone(), edge.edge.origin_feature, edge.edge.path.clone(), edge.index), &edge.edge))
                .collect();
            let mut excluded = BTreeSet::new();
            for (saved, found) in rule.exclude.iter().zip(resolved) {
                if let Some(index) = found.edge_index
                    && let Some(edge) = by_index.get(&(saved.body.clone(), saved.origin_feature, saved.path.clone(), index))
                {
                    excluded.insert((edge.body.clone(), edge.origin_feature, edge.path.clone(), edge.name.clone()));
                }
            }
            Ok(candidates
                .into_iter()
                .filter(|mark| {
                    !mark
                        .sources
                        .iter()
                        .any(|edge| excluded.contains(&(edge.body.clone(), edge.origin_feature, edge.path.clone(), edge.name.clone())))
                })
                .map(|mark| {
                    let centre = frame.to_paper(view.basis.to_world(mark.center)) + *at;
                    let result = group(*id, centre, mark.radius * frame.scale().factor(), AUTO_OVERSHOOT_MM);
                    automatic(*id, result.map_err(|e| e.to_string()))
                })
                .collect())
        })();
        match result {
            Ok(marks) => groups.extend(marks),
            Err(err) => {
                let msg = match &err {
                    crate::EngineError::BadParams { msg, .. } => msg.clone(),
                    _ => err.to_string(),
                };
                groups.push(automatic(*id, Err(msg)));
            }
        }
    }
    groups
}

fn automatic(view: u64, result: std::result::Result<Group, String>) -> Mark {
    let (group, why) = match result {
        Ok(group) => (Some(group), None),
        Err(why) => (None, Some(why)),
    };
    Mark { object: view, view, kind: ObjectKind::CentreMark, group, why }
}

/// Explain annotations whose view has no drawable frame.
pub(super) fn unframed(drawing: &Drawing, id: u64, status: &super::Status) -> Vec<Mark> {
    let apart = crate::drawing_view::unsupported_centre_view(drawing, id);
    let manual_why =
        apart.map_or_else(|| "its view has no frame".to_string(), |apart| format!("centre annotations on {apart} are not supported yet"));
    let mut marks: Vec<_> = drawing
        .centre_marks
        .iter()
        .filter(|mark| mark.view == id)
        .map(|mark| Mark { object: mark.id, view: id, kind: ObjectKind::CentreMark, group: None, why: Some(manual_why.clone()) })
        .collect();
    marks.extend(drawing.centre_lines.iter().filter(|line| line.view == id).map(|line| Mark {
        object: line.id,
        view: id,
        kind: ObjectKind::CentreLine,
        group: None,
        why: Some(manual_why.clone()),
    }));
    marks.extend(drawing.centre_circles.iter().filter(|circle| circle.view == id).map(|circle| Mark {
        object: circle.id,
        view: id,
        kind: ObjectKind::CentreLine,
        group: None,
        why: Some(manual_why.clone()),
    }));
    if drawing.view(id).is_some_and(|view| view.centre_marks.is_some()) {
        let reason = if let Some(apart) = apart {
            apart_why(apart)
        } else {
            format!(
                "cannot draw automatic centre marks without a drawable view frame: {}",
                status.reason().unwrap_or_else(|| "view was left out".into())
            )
        };
        marks.push(automatic(id, Err(reason)));
    }
    marks
}

/// Eligible sources for a saved view, independent of exclusions.
pub(super) fn candidates(s: &Session, id: u64) -> Result<Vec<MarkCandidate>> {
    let drawing = s.drawing(CMD)?;
    if drawing.view(id).and_then(crate::drawing_view::no_model_edges).is_some() {
        return Ok(Vec::new());
    }
    let view = drawing.resolve_view(id).map_err(|e| bad(CMD, e.to_string()))?;
    if let Some(apart) = crate::drawing_view::unsupported_centre_view(drawing, id) {
        return Err(bad(CMD, apart_why(apart)));
    }
    let copy = (!s.pending_moves.is_empty()).then(|| super::designed(s));
    let shown = match drawing_view::shown(copy.as_ref().unwrap_or(s)) {
        Ok(shown) => shown,
        Err(Unmeasured::NoBodies) => return Ok(Vec::new()),
        Err(why) => return Err(bad(CMD, format!("cannot scan shown bodies: {}", why.name()))),
    };
    scan(&shown.of_view(&drawing_view::DrawnView::new(s, view.clone())), &view).map(|(_, marks)| marks)
}

fn scan(shown: &ShownSet, view: &ResolvedView) -> Result<(Vec<CircularEdge>, Vec<MarkCandidate>)> {
    let mut edges = Vec::new();
    for item in &shown.bodies {
        let Some(body) = shown.body(item) else { return Err(bad(CMD, "a shown body no longer exists")) };
        if body.body.is_mesh() {
            continue;
        }
        edges.extend(circular_edges(body, &item.path, &view.basis).map_err(|e| bad(CMD, e.to_string()))?);
        if edges.len() > MAX_GROUP_EDGES {
            return Err(bad(CMD, format!("more than {MAX_GROUP_EDGES} automatic-mark edges to group")));
        }
    }
    let marks = group_candidates(&edges).map_err(|e| bad(CMD, e.to_string()))?;
    Ok((edges, marks))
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
    let start = solidcraft_kernel::planar::direction_angle([centre.x, centre.y], [first.x, first.y]);
    let round = solidcore_record::Seg2::Arc { center: centre, radius, start, sweep: std::f64::consts::TAU };
    let mut items = vec![Item::Stroke { path: vec![round], closed: true, width_mm: WIDTH_MM, pattern: Some(chain(0.0)) }];
    for (at, hole) in holes {
        let unit = solidcraft_kernel::planar::unit_between([centre.x, centre.y], [at.x, at.y])
            .ok_or_else(|| bad(CMD, "a hole of a centre circle sits at its centre"))?;
        let out = Vec2::from(unit) * *hole;
        let line = drawing_centre_mark::centre_line(*at - out, *at + out, overshoot).map_err(|e| bad(CMD, e.to_string()))?;
        items.push(stroke(line));
    }
    Ok(Group { object: id, kind: ObjectKind::CentreLine, items })
}

fn stroke(line: solidcore_record::Seg2) -> Item {
    let (a, b) = (line.start(), line.end());
    let length = solidcraft_kernel::planar::straight_length([a.x, a.y], [b.x, b.y]);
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
