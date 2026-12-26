//! Manual centre marks, lines and pitch circles on a sheet. References are resolved from the current
//! model; a lost reference has no strokes and remains inspectable through its command.

use std::collections::{BTreeMap, BTreeSet};

use cad_values::{Plane, Seg2, Vec2, Vec3};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::auto_marks::{
    CircularEdge, LineCandidate, MAX_GROUP_EDGES, MarkCandidate, axis_lines, bolt_circles, circular_edges, group_candidates, resolve_exclusions,
};
use solidcraft_doc::drawing::centre_line::ENDS;
use solidcraft_doc::drawing::centre_mark::ARMS;
use solidcraft_doc::drawing::view::{Cut, ResolvedView};
use solidcraft_feature_drawing::{detail_window, drawing_centre_mark};
use solidcraft_geom::Aabb2;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::line::{LineGroup, LineKind};
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Dashes, Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;

use super::{CMD, CentreEnd, CentreState, is_iso_a_sheet};
use crate::drawing_view::{self, ShownSet, Unmeasured};
use crate::params::bad;
use crate::{Result, Session};

/// How far a centre mark reaches beyond its circle, on paper (millimetres, independent of view
/// scale): automatic marks' and the Center Mark tool's.
pub const CENTRE_MARK_OVERSHOOT_MM: f64 = 2.0;

fn view_line_group(drawing: &Drawing, view: u64) -> LineGroup {
    drawing.resolve_view(view).map(|resolved| resolved.line_group.value).unwrap_or_else(|_| {
        drawing
            .view(view)
            .and_then(|v| drawing.sheets.iter().find(|sheet| sheet.id == v.sheet))
            .and_then(|sheet| sheet.line_group)
            .unwrap_or(drawing.line_group)
    })
}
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
    /// The fonts its group's text runs use, if any.
    pub fonts: Vec<Font>,
    /// Whether its text waits only until the search for a font to fall back to answers.
    pub pending: bool,
    /// An automatic centre mark's or centre line's rim, which names it to
    /// `drawing.auto_center_mark.exclude` (#34859), and whether it is a centre line. None for
    /// everything else, a bolt circle included.
    pub rim: Option<(solidcraft_doc::drawing::dimension::ModelEdge, bool)>,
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

/// Straight centre-mark and centreline strokes in `marks`, in their view-local paper coordinates,
/// for linear dimensions anchored to a hole or circle centre to start their extension lines a gap
/// past the end of the centre mark or centreline.
pub(super) fn centre_strokes(marks: &[Mark]) -> Vec<(Vec2, Vec2)> {
    let mut strokes = Vec::new();
    for mark in marks {
        if !matches!(mark.kind, ObjectKind::CentreMark | ObjectKind::CentreLine) {
            continue;
        }
        let Some(group) = &mark.group else { continue };
        for item in &group.items {
            if let Item::Stroke { path, .. } = item {
                for seg in path {
                    if let Seg2::Line { a, b } = *seg {
                        strokes.push((a, b));
                    }
                }
            }
        }
    }
    strokes
}

/// All centre annotations (manual and automatic centre marks, centre lines and pitch circles) on
/// `frames`, without GD&T frames or datum features. Unlike [`groups`], this does not depend on
/// laid-out dimensions, so it can run before dimensions are laid out.
pub(super) fn centre_groups(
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
    let view_info: BTreeMap<_, _> = frames
        .keys()
        .map(|&id| {
            let iso = drawing
                .view(id)
                .and_then(|view| drawing.sheets.iter().find(|sheet| sheet.id == view.sheet))
                .is_some_and(|sheet| is_iso_a_sheet(sheet));
            (id, (drawing_view::unsupported_centre_view(drawing, id), view_line_group(drawing, id), iso))
        })
        .collect();
    let mut groups = Vec::new();
    for (i, mark) in marks.into_iter().enumerate() {
        let (apart, line_group, iso) = view_info.get(&mark.view).copied().unwrap_or((None, drawing.line_group, false));
        let result = if let Some(apart) = apart {
            Err(format!("centre annotations on {apart} are not supported yet"))
        } else {
            match (frames.get(&mark.view), &resolved) {
                (Some((frame, at)), Ok(found)) => match found.get(i) {
                    Some(found) => match (found.centre, found.projected_radii_mm) {
                        (Some(centre), Some(radii)) => {
                            let paper = radii.map(|r| r * frame.scale().factor());
                            group_ends(mark.id, frame.to_paper(centre) + *at, paper, mark.ends(), line_group, iso).map_err(|e| e.to_string())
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
        groups.push(Mark {
            object: mark.id,
            view: mark.view,
            kind: ObjectKind::CentreMark,
            group,
            why,
            fonts: Vec::new(),
            pending: false,
            rim: None,
        });
    }
    for (i, line) in lines.into_iter().enumerate() {
        let (apart, line_group, iso) = view_info.get(&line.view).copied().unwrap_or((None, drawing.line_group, false));
        let result = if let Some(apart) = apart {
            Err(format!("centre annotations on {apart} are not supported yet"))
        } else {
            match (frames.get(&line.view), &resolved_lines) {
                (Some((frame, at)), Ok(found)) => match found.get(i) {
                    Some(found) => match found.points {
                        Some(points) => {
                            drawing_centre_mark::centre_line_ends(frame.to_paper(points[0]) + *at, frame.to_paper(points[1]) + *at, line.ends())
                                .map(|segment| Group { object: line.id, kind: ObjectKind::CentreLine, items: vec![stroke(segment, line_group, iso)] })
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
        groups.push(Mark {
            object: line.id,
            view: line.view,
            kind: ObjectKind::CentreLine,
            group,
            why,
            fonts: Vec::new(),
            pending: false,
            rim: None,
        });
    }
    let wanted_circles: Vec<_> = circles.iter().map(|circle| circle.id).collect();
    let resolved_circles = s.doc.resolve_centre_circles(&s.model, drawing, &wanted_circles);
    for (i, circle) in circles.into_iter().enumerate() {
        let (apart, line_group, iso) = view_info.get(&circle.view).copied().unwrap_or((None, drawing.line_group, false));
        let result = if let Some(apart) = apart {
            Err(format!("centre annotations on {apart} are not supported yet"))
        } else {
            match (frames.get(&circle.view), &resolved_circles) {
                (Some((frame, at)), Ok(found)) => match found.get(i) {
                    Some(found) => match &found.circle {
                        Some(round) => {
                            let paper = |p| frame.to_paper(p) + *at;
                            let scale = frame.scale().factor();
                            let holes: Vec<_> = round.holes.iter().map(|(centre, radius)| (paper(*centre), radius * scale)).collect();
                            circle_group(circle.id, paper(round.centre), round.radius_mm * scale, &holes, circle.overshoot_mm, line_group, iso)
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
        groups.push(Mark {
            object: circle.id,
            view: circle.view,
            kind: ObjectKind::CentreLine,
            group,
            why,
            fonts: Vec::new(),
            pending: false,
            rim: None,
        });
    }
    for (id, (frame, at)) in frames {
        let Some(view) = drawing.view(*id) else { continue };
        if crate::drawing_view::no_model_edges(view).is_some() {
            continue;
        }
        let Some(rule) = view.centre_marks.as_ref() else { continue };
        let iso = view_info.get(id).is_some_and(|&(_, _, iso)| iso);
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
            let (edges, candidates, lines) = scan(&shown.of_view(&drawing_view::DrawnView::new(s, view.clone())), &view)?;
            let resolved = resolve_exclusions(&s.doc, &s.model, &rule.exclude).map_err(|e| bad(CMD, e.to_string()))?;
            let rims = lines.iter().flat_map(|line| line.indices.iter().zip(&line.sources));
            let by_index: BTreeMap<_, _> = edges
                .iter()
                .map(|edge| (edge.index, &edge.edge))
                .chain(rims.map(|(index, edge)| (*index, edge)))
                .map(|(index, edge)| ((edge.body.clone(), edge.origin_feature, edge.path.clone(), index), edge))
                .collect();
            let mut excluded = BTreeSet::new();
            for (saved, found) in rule.exclude.iter().zip(resolved) {
                if let Some(index) = found.edge_index
                    && let Some(edge) = by_index.get(&(saved.body.clone(), saved.origin_feature, saved.path.clone(), index))
                {
                    excluded.insert((edge.body.clone(), edge.origin_feature, edge.path.clone(), edge.name.clone()));
                }
            }
            let is_excluded = |sources: &[solidcraft_doc::drawing::dimension::ModelEdge]| {
                sources.iter().any(|edge| excluded.contains(&(edge.body.clone(), edge.origin_feature, edge.path.clone(), edge.name.clone())))
            };
            let dropped: Vec<bool> = candidates.iter().map(|mark| is_excluded(&mark.sources)).collect();
            let mut out: Vec<Mark> = candidates
                .iter()
                .zip(&dropped)
                .filter(|(_, dropped)| !**dropped)
                .map(|(mark, _)| {
                    let centre = frame.to_paper(view.basis.to_world(mark.center)) + *at;
                    let result = group(*id, centre, mark.radius * frame.scale().factor(), CENTRE_MARK_OVERSHOOT_MM, view.line_group.value, iso);
                    automatic(*id, result.map_err(|e| e.to_string()), mark.sources.first().map(|rim| (rim.clone(), false)))
                })
                .collect();
            // The circle through the centres of holes laid evenly round one circle, read from every
            // hole before exclusions: it stays while any of its holes keeps its mark.
            let circles = bolt_circles(&candidates, &view.basis).map_err(|e| bad(CMD, e.to_string()))?;
            for circle in circles.circles {
                if circle.holes.iter().all(|hole| dropped.get(*hole).copied().unwrap_or(true)) {
                    continue;
                }
                let centre = frame.to_paper(view.basis.to_world(circle.center)) + *at;
                out.push(automatic(
                    *id,
                    Ok(bolt_circle_group(*id, centre, circle.diameter / 2.0 * frame.scale().factor(), view.line_group.value, iso)),
                    None,
                ));
            }
            // The centre line of each round feature the view sees from the side, kept unless one of
            // its rims is excluded.
            for line in lines.iter().filter(|line| !is_excluded(&line.sources)) {
                let [a, b] = line.ends.map(|end| frame.to_paper(end) + *at);
                let drawn = drawing_centre_mark::centre_line(a, b, CENTRE_MARK_OVERSHOOT_MM).map(|segment| Group {
                    object: *id,
                    kind: ObjectKind::CentreMark,
                    items: vec![stroke(segment, view.line_group.value, iso)],
                });
                out.push(automatic(*id, drawn.map_err(|e| e.to_string()), line.sources.first().map(|rim| (rim.clone(), true))));
            }
            Ok(out)
        })();
        match result {
            Ok(marks) => groups.extend(marks),
            Err(err) => {
                let msg = match &err {
                    crate::EngineError::BadParams { msg, .. } => msg.clone(),
                    _ => err.to_string(),
                };
                groups.push(automatic(*id, Err(msg), None));
            }
        }
    }
    let windows = detail_windows(drawing, frames);
    if !windows.is_empty() {
        for mark in &mut groups {
            to_detail_window(&windows, mark);
        }
    }
    groups
}

pub(super) fn groups(
    s: &Session,
    drawing: &Drawing,
    frames: &BTreeMap<u64, (ViewFrame, Vec2)>,
    shown: Option<&std::result::Result<ShownSet, Unmeasured>>,
    dimensions: &super::gdt::DimensionLines,
    wait: bool,
) -> Vec<Mark> {
    let mut out = super::gdt::groups(s, drawing, frames, dimensions);
    out.extend(centre_groups(s, drawing, frames, shown));
    out.extend(super::manual_weld::groups(s, drawing, frames, wait));
    out
}

/// The windows of the detail views among `frames`, in the sheet coordinates the marks are built
/// in: each view's region on its parent's plane, through its frame, moved as its marks are.
fn detail_windows(drawing: &Drawing, frames: &BTreeMap<u64, (ViewFrame, Vec2)>) -> BTreeMap<u64, solidcraft_geom::drawing_detail::Shape> {
    use solidcraft_geom::drawing_detail::Shape;
    let mut out = BTreeMap::new();
    for (id, (frame, at)) in frames {
        let Some(region) = drawing
            .view(*id)
            .filter(|view| matches!(view.kind, solidcraft_doc::drawing::view::ViewKind::Detail { .. }))
            .and_then(|_| drawing.resolve_view(*id).ok())
            .and_then(|view| view.detail)
        else {
            continue;
        };
        let window = match crate::drawing_view::detail_window(&region, frame) {
            Shape::Circle { centre, radius } => Shape::Circle { centre: centre + *at, radius },
            Shape::Rectangle(b) => Shape::Rectangle(solidcraft_geom::Aabb2 { min: b.min + *at, max: b.max + *at }),
        };
        out.insert(*id, window);
    }
    out
}

/// A detail view's centre marks and lines cut to its window, as its lines are: what lies outside
/// is not drawn, and a mark wholly outside draws nothing. Feature frames and datum boxes are
/// placed by their owner and kept whole.
fn to_detail_window(windows: &BTreeMap<u64, solidcraft_geom::drawing_detail::Shape>, mark: &mut Mark) {
    if !matches!(mark.kind, ObjectKind::CentreMark | ObjectKind::CentreLine) {
        return;
    }
    let (Some(group), Some(window)) = (mark.group.as_ref(), windows.get(&mark.view)) else {
        return;
    };
    match solidcraft_geom::paper::clip::clipped(group, &detail_window::to_clip(*window)) {
        Ok(cut) if cut.items.is_empty() => mark.group = None,
        Ok(cut) => mark.group = Some(cut),
        Err(e) => {
            mark.group = None;
            mark.why = Some(format!("its detail window can't cut it: {e}"));
        }
    }
}

fn automatic(view: u64, result: std::result::Result<Group, String>, rim: Option<(solidcraft_doc::drawing::dimension::ModelEdge, bool)>) -> Mark {
    let (group, why) = match result {
        Ok(group) => (Some(group), None),
        Err(why) => (None, Some(why)),
    };
    Mark { object: view, view, kind: ObjectKind::CentreMark, group, why, fonts: Vec::new(), pending: false, rim }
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
        .map(|mark| Mark {
            object: mark.id,
            view: id,
            kind: ObjectKind::CentreMark,
            group: None,
            why: Some(manual_why.clone()),
            fonts: Vec::new(),
            pending: false,
            rim: None,
        })
        .collect();
    marks.extend(drawing.centre_lines.iter().filter(|line| line.view == id).map(|line| Mark {
        object: line.id,
        view: id,
        kind: ObjectKind::CentreLine,
        group: None,
        why: Some(manual_why.clone()),
        fonts: Vec::new(),
        pending: false,
        rim: None,
    }));
    marks.extend(drawing.centre_circles.iter().filter(|circle| circle.view == id).map(|circle| Mark {
        object: circle.id,
        view: id,
        kind: ObjectKind::CentreLine,
        group: None,
        why: Some(manual_why.clone()),
        fonts: Vec::new(),
        pending: false,
        rim: None,
    }));
    marks.extend(drawing.weld_annotations.iter().filter(|weld| weld.view == id).map(|weld| Mark {
        object: weld.id,
        view: id,
        kind: ObjectKind::WeldAnnotation,
        group: None,
        why: Some("its view has no frame".into()),
        fonts: Vec::new(),
        pending: false,
        rim: None,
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
        marks.push(automatic(id, Err(reason), None));
    }
    marks
}

/// Eligible marks and lines for a saved view, independent of exclusions.
pub(super) fn candidates(s: &Session, id: u64) -> Result<(Vec<MarkCandidate>, Vec<LineCandidate>)> {
    let drawing = s.drawing(CMD)?;
    if drawing.view(id).and_then(crate::drawing_view::no_model_edges).is_some() {
        return Ok((Vec::new(), Vec::new()));
    }
    let view = drawing.resolve_view(id).map_err(|e| bad(CMD, e.to_string()))?;
    if let Some(apart) = crate::drawing_view::unsupported_centre_view(drawing, id) {
        return Err(bad(CMD, apart_why(apart)));
    }
    let copy = (!s.pending_moves.is_empty()).then(|| super::designed(s));
    let shown = match drawing_view::shown(copy.as_ref().unwrap_or(s)) {
        Ok(shown) => shown,
        Err(Unmeasured::NoBodies) => return Ok((Vec::new(), Vec::new())),
        Err(why) => return Err(bad(CMD, format!("cannot scan shown bodies: {}", why.name()))),
    };
    scan(&shown.of_view(&drawing_view::DrawnView::new(s, view.clone())), &view).map(|(_, marks, lines)| (marks, lines))
}

/// The shown bodies' circular edges, the marks they group into, and the centre lines of the round
/// features the view sees from the side.
fn scan(shown: &ShownSet, view: &ResolvedView) -> Result<(Vec<CircularEdge>, Vec<MarkCandidate>, Vec<LineCandidate>)> {
    let mut edges = Vec::new();
    let mut lines = Vec::new();
    for item in &shown.bodies {
        let Some(body) = shown.body(item) else { return Err(bad(CMD, "a shown body no longer exists")) };
        // A section of its cut faces alone leaves out reference parts, as they aren't cut.
        let alone = view.cut.as_ref().is_some_and(|cut| cut.faces_only.is_some());
        if body.body.is_mesh() || (alone && item.reference) {
            continue;
        }
        // A section view marks only what its cut keeps. A part drawn uncut keeps all of it.
        let cut = view.cut.as_ref().filter(|cut| !item.reference && drawing_view::not_cut_yet_kind(cut.line.kind()).is_none());
        let mut found = circular_edges(body, &item.path, &view.basis).map_err(|e| bad(CMD, e.to_string()))?;
        match cut.filter(|cut| cut.faces_only.is_some()) {
            Some(cut) => found = cut_circles(found, cut, &view.basis),
            None => found.retain(|edge| cut_keeps(cut, view.basis.offset(edge.depth).to_world(edge.center))),
        }
        edges.extend(found);
        if edges.len() > MAX_GROUP_EDGES {
            return Err(bad(CMD, format!("more than {MAX_GROUP_EDGES} automatic-mark edges to group")));
        }
        let mut found = axis_lines(body, &item.path, &view.basis).map_err(|e| bad(CMD, e.to_string()))?;
        found.retain(|line| cut_keeps_part(cut, line.ends));
        lines.extend(found);
    }
    let marks = group_candidates(&edges).map_err(|e| bad(CMD, e.to_string()))?;
    Ok((edges, marks, lines))
}

/// How near, in millimetres, a point and a cutting line count as the same place.
const ON_CUT_MM: f64 = 1e-6;

/// The circles that a section showing its cut faces alone marks, of `found`, one body's circular edges on
/// its plane `basis`: those in the cutting plane, and both rims of every round wall that runs through it,
/// as a hole drilled through the part or a shaft does. The cut leaves such a wall a circle, which its
/// rims name.
fn cut_circles(found: Vec<CircularEdge>, cut: &Cut, basis: &Plane) -> Vec<CircularEdge> {
    let Some(on) = cut.line.points().first().map(|point| basis.height(cut.parent.to_world(*point))) else { return Vec::new() };
    let mut walls: BTreeMap<u32, Vec<&CircularEdge>> = BTreeMap::new();
    for edge in &found {
        edge.faces.iter().for_each(|face| walls.entry(*face).or_default().push(edge));
    }
    // A flat face's circles all lie at one depth, so only a wall has some on either side.
    walls.retain(|_, rims| rims.iter().any(|rim| rim.depth < on) && rims.iter().any(|rim| rim.depth > on));
    let round = |a: &CircularEdge, b: &CircularEdge| a.center.dist(b.center) <= ON_CUT_MM && (a.radius - b.radius).abs() <= ON_CUT_MM;
    let through = |edge: &CircularEdge| {
        let rims = edge.faces.iter().filter_map(|face| walls.get(face)).flatten();
        rims.into_iter().any(|other| (other.depth < on) != (edge.depth < on) && round(edge, other))
    };
    let kept: Vec<bool> = found.iter().map(|edge| (edge.depth - on).abs() <= ON_CUT_MM || through(edge)).collect();
    found.into_iter().zip(kept).filter_map(|(edge, kept)| kept.then_some(edge)).collect()
}

/// Whether a section view's `cut` keeps the model point `at`: it lies on the arrows' side of the
/// cutting line, or on the line. A section of its cut faces alone keeps only what lies on the line, for
/// nothing behind it is drawn. Without a cut everything is kept.
fn cut_keeps(cut: Option<&Cut>, at: Vec3) -> bool {
    let Some(cut) = cut else { return true };
    let p = cut.parent.to_local(at);
    if cut.faces_only.is_some() {
        return match cut.line.points() {
            &[a, b, ..] => cad_geom::loop_lines::foot(p, [a, b]).is_some_and(|on_line| on_line.dist(p) <= ON_CUT_MM),
            _ => false,
        };
    }
    let mut around = Aabb2::EMPTY;
    around.add(p);
    let Ok(region) = cut.line.kept(around) else { return true };
    region.contains(p) || region.outer.segs.iter().any(|seg| p.dist(seg.point_at(seg.closest_param(p))) <= ON_CUT_MM)
}

/// Whether `cut` keeps any part of the axis from one of `ends` to the other. An axis seen from the side
/// runs along the cutting line's legs, so what is kept of it changes only level with the line's corners:
/// each stretch between two corners is asked at its middle.
fn cut_keeps_part(cut: Option<&Cut>, ends: [Vec3; 2]) -> bool {
    let Some(of) = cut else { return true };
    if ends.iter().any(|end| cut_keeps(cut, *end)) {
        return true;
    }
    let [a, b] = ends.map(|end| of.parent.to_local(end));
    let axis = Seg2::Line { a, b };
    let mut at: Vec<f64> = of.line.points().iter().map(|corner| axis.closest_param(*corner)).collect();
    at.sort_by(f64::total_cmp);
    at.windows(2).any(|w| match w {
        [from, to] => cut_keeps(cut, of.parent.to_world(axis.point_at((from + to) * 0.5))),
        _ => false,
    })
}

/// The common paper construction for manual marks and later automatic marks.
pub(super) fn group(id: u64, centre: Vec2, radius: f64, overshoot: f64, line_group: LineGroup, iso: bool) -> Result<Group> {
    group_ends(id, centre, [radius; 2], [overshoot; 4], line_group, iso)
}

/// [`group`] with each arm its own overshoot, in [`ARMS`] order: a manual mark's [`CentreMark::ends`].
///
/// [`CentreMark::ends`]: solidcraft_doc::drawing::centre_mark::CentreMark::ends
fn group_ends(id: u64, centre: Vec2, radii: [f64; 2], overshoot: [f64; 4], line_group: LineGroup, iso: bool) -> Result<Group> {
    let lines = drawing_centre_mark::projected_strokes(centre, radii, overshoot).map_err(|e| bad(CMD, e.to_string()))?;
    let items = lines.into_iter().map(|line| stroke(line, line_group, iso)).collect();
    Ok(Group { object: id, kind: ObjectKind::CentreMark, items })
}

/// The ends of a manual centre mark's arms, or of a centre line, where `mark`'s group draws them
/// before gaps are cut, in its record's order: for the grips that drag them on the sheet. None for an
/// automatic mark, a pitch circle or a GD&T frame, and for one not drawn whole (a detail window cut).
pub(super) fn ends(mark: &Mark) -> Option<CentreState> {
    use solidcraft_kernel::api::record::Seg2;
    if mark.object == mark.view {
        return None;
    }
    let lines: Vec<(Vec2, Vec2)> = mark
        .group
        .as_ref()?
        .items
        .iter()
        .map(|item| match item {
            Item::Stroke { path, .. } => match path.as_slice() {
                [Seg2::Line { a, b }] => Some((*a, *b)),
                _ => None,
            },
            _ => None,
        })
        .collect::<Option<_>>()?;
    let end = |key, end_mm, from_mm| CentreEnd { key, end_mm, from_mm };
    let ends = match (mark.kind, lines.as_slice()) {
        // The cross: from the -x end to the +x end, then from -y to +y ([`drawing_centre_mark::strokes_ends`]).
        (ObjectKind::CentreMark, &[(nx, px), (ny, py)]) => {
            let [plus_x, plus_y, minus_x, minus_y] = ARMS;
            vec![end(plus_x, px, nx), end(plus_y, py, ny), end(minus_x, nx, px), end(minus_y, ny, py)]
        }
        (ObjectKind::CentreLine, &[(a, b)]) => {
            let [past_a, past_b] = ENDS;
            vec![end(past_a, a, b), end(past_b, b, a)]
        }
        _ => return None,
    };
    Some(CentreState { object: mark.object, kind: mark.kind, ends })
}

/// A pitch circle on paper ([`drawing_centre_mark::pitch_circle`]): its two halves chain-dashed as
/// a bolt circle's are, and a centre line through each hole. Points and radii are paper mm.
fn circle_group(id: u64, centre: Vec2, radius: f64, holes: &[(Vec2, f64)], overshoot: f64, line_group: LineGroup, iso: bool) -> Result<Group> {
    let (halves, lines) = drawing_centre_mark::pitch_circle(centre, radius, holes, overshoot).map_err(|e| bad(CMD, e.to_string()))?;
    let d = LineKind::Centre.width_mm(line_group);
    let round = halves.map(|half| Item::Stroke {
        path: vec![half],
        closed: false,
        width_mm: d,
        pattern: Some(chain(radius * std::f64::consts::PI, line_group, iso)),
    });
    let items = round.into_iter().chain(lines.into_iter().map(|line| stroke(line, line_group, iso))).collect();
    Ok(Group { object: id, kind: ObjectKind::CentreLine, items })
}

/// The pitch circle of a bolt pattern as a chain-dashed stroke of two half circles, `radius`
/// paper millimetres about `centre`, each with a long dash centred at its middle. A radius that is
/// not finite and positive has no strokes.
pub(super) fn bolt_circle_group(id: u64, centre: Vec2, radius: f64, line_group: LineGroup, iso: bool) -> Group {
    use std::f64::consts::PI;
    let d = LineKind::Centre.width_mm(line_group);
    let mut items = Vec::new();
    if centre.is_finite() && radius.is_finite() && radius > 0.0 {
        for start in [0.0, PI] {
            let arc = solidcraft_kernel::api::record::Seg2::Arc { center: centre, radius, start, sweep: PI };
            items.push(Item::Stroke { path: vec![arc], closed: false, width_mm: d, pattern: Some(chain(radius * PI, line_group, iso)) });
        }
    }
    Group { object: id, kind: ObjectKind::CentreMark, items }
}

pub(super) fn stroke(line: cad_values::Seg2, line_group: LineGroup, iso: bool) -> Item {
    let (a, b) = (line.start(), line.end());
    let length = solidcraft_feature_drawing::ops::paper_gaps::straight_length([a.x, a.y], [b.x, b.y]);
    let d = LineKind::Centre.width_mm(line_group);
    Item::Stroke { path: vec![line], closed: false, width_mm: d, pattern: Some(chain(length, line_group, iso)) }
}

/// The chain line's dashes, with a long dash centred on the path's midpoint.
fn chain(length: f64, group: LineGroup, iso: bool) -> Dashes {
    if iso {
        return drawing_view::chain_line(1, group, length);
    }
    let width_mm = LineKind::Centre.width_mm(group);
    let long = 20.0 * width_mm;
    let lengths_mm = vec![long, 3.0 * width_mm, width_mm, 3.0 * width_mm];
    drawing_view::centred_dashes(lengths_mm, length)
}

/// Apply the same sheet obstacles to manual and automatic centre strokes at assembly time.
pub(super) fn cut_gaps(mut group: Group, gaps: &mut drawing_centre_mark::GapCutter<'_>) -> std::result::Result<Group, String> {
    let mut items = Vec::new();
    for item in group.items {
        match item {
            Item::Stroke { path, closed: false, width_mm, pattern: Some(pattern) } if path.len() == 1 => {
                let pieces = match path.first().copied() {
                    Some(solidcraft_kernel::api::record::Seg2::Line { a, b }) => gaps.cut(a, b).map_err(|e| e.to_string())?,
                    Some(solidcraft_kernel::api::record::Seg2::Arc { center, radius, start, sweep }) => {
                        gaps.cut_arc(center, radius, start, sweep).map_err(|e| e.to_string())?
                    }
                    _ => {
                        items.push(Item::Stroke { path, closed: false, width_mm, pattern: Some(pattern) });
                        continue;
                    }
                };
                let period: f64 = pattern.lengths_mm.iter().sum();
                for (piece, from) in pieces {
                    items.push(Item::Stroke {
                        path: vec![piece],
                        closed: false,
                        width_mm,
                        pattern: Some(Dashes { lengths_mm: pattern.lengths_mm.clone(), phase_mm: (pattern.phase_mm + from).rem_euclid(period) }),
                    });
                }
            }
            other => items.push(other),
        }
    }
    group.items = items;
    Ok(group)
}
