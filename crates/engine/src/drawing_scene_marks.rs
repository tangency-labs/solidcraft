//! Manual centre marks, lines and pitch circles on a sheet. References are resolved from the current
//! model; a lost reference has no strokes and remains inspectable through its command.

use std::collections::{BTreeMap, BTreeSet};

use cad_values::{Plane, Seg2, Vec2, Vec3};
use solidcraft_doc::ModelBody;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::auto_marks::{
    CircularEdge, LineCandidate, MAX_GROUP_EDGES, MarkCandidate, arc_candidates, axis_lines, bolt_circles, circles_across, circular_edges,
    grid_lines, group_candidates, hole_marks, resolve_exclusions,
};
use solidcraft_doc::drawing::centre_circle::CentreCircle;
use solidcraft_doc::drawing::centre_line::ENDS;
use solidcraft_doc::drawing::centre_mark::{ARMS, CentreStyle};
use solidcraft_doc::drawing::dimension::ModelEdge;
use solidcraft_doc::drawing::view::{Cut, ResolvedView};
use solidcraft_feature_drawing::{detail_window, drawing_centre_mark};
use solidcraft_geom::Aabb2;
use solidcraft_geom::drawing_detail::Shape;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::line::{LineGroup, LineKind, Pen, Pens};
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Dashes, Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;

use super::{CMD, CentreEnd, CentreState, is_iso_a_sheet};
use crate::drawing_view::{self, ShownSet, Unmeasured};
use crate::params::bad;
use crate::{Result, Session};

/// How far a centre mark reaches beyond its circle, on paper (millimetres, independent of view
/// scale), in a drawing with no centre style of its own: automatic marks' and the Center Mark tool's
/// ([`CentreStyle::DEFAULT`]). A drawing's own style may set another ([`Drawing::centre_style`]).
pub const CENTRE_MARK_OVERSHOOT_MM: f64 = CentreStyle::DEFAULT.extension_mm;

fn view_pens(drawing: &Drawing, view: u64) -> Pens {
    drawing.resolve_view(view).map(|resolved| resolved.pens()).unwrap_or_else(|_| match drawing.view(view) {
        Some(v) => drawing.sheet_pens(v.sheet),
        None => Pens::new(drawing.line_group, drawing.line_weights),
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
    /// Its ends as they were before its view's window cut it. None for one no window cuts.
    pub whole: Option<CentreState>,
}

impl Mark {
    /// Moved `by` on paper, with its ends.
    pub fn move_by(&mut self, by: Vec2) {
        self.group = self.group.as_ref().map(|group| super::moved(group, by));
        if let Some(whole) = &mut self.whole {
            whole.window = whole.window.map(|window| window_moved(window, by));
            for end in &mut whole.ends {
                (end.end_mm, end.from_mm) = (end.end_mm + by, end.from_mm + by);
            }
        }
    }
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
/// past the end of the centre mark or centreline. A cross drawn with a gap gives its whole strokes
/// too, as if it had none: its arms alone don't run through the centre, so nothing would start past them.
pub(super) fn centre_strokes(marks: &[Mark]) -> Vec<(Vec2, Vec2)> {
    let mut strokes = Vec::new();
    for mark in marks {
        if !matches!(mark.kind, ObjectKind::CentreMark | ObjectKind::CentreLine) {
            continue;
        }
        let Some(group) = &mark.group else { continue };
        let first = strokes.len();
        for item in &group.items {
            if let Item::Stroke { path, .. } = item {
                for seg in path {
                    if let Seg2::Line { a, b } = *seg {
                        strokes.push((a, b));
                    }
                }
            }
        }
        // The four arms come first, in [`ARMS`] order, each from its inner end out, then the small cross
        // if it has one ([`drawing_centre_mark::styled_strokes`]).
        if matches!(mark.kind, ObjectKind::CentreMark)
            && let Some(&[(_, plus_x), (_, plus_y), (_, minus_x), (_, minus_y), ref small @ ..]) = strokes.get(first..)
            && matches!(small.len(), 0 | 2)
        {
            strokes.extend([(minus_x, plus_x), (minus_y, plus_y)]);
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
    let style = drawing.centre_style();
    let wanted: Vec<_> = marks.iter().map(|mark| mark.id).collect();
    let resolved = s.doc.resolve_centre_marks(&s.model, drawing, &wanted);
    let wanted_lines: Vec<_> = lines.iter().map(|line| line.id).collect();
    let resolved_lines = s.doc.resolve_centre_lines(&s.model, drawing, &wanted_lines);
    let view_info: BTreeMap<_, _> =
        frames.keys().map(|&id| (id, (drawing_view::unsupported_centre_view(drawing, id), view_pens(drawing, id), iso_view(drawing, id)))).collect();
    let mut groups = Vec::new();
    for (i, mark) in marks.into_iter().enumerate() {
        let (apart, line_group, iso) =
            view_info.get(&mark.view).copied().unwrap_or((None, Pens::new(drawing.line_group, drawing.line_weights), false));
        let result = if let Some(apart) = apart {
            Err(format!("centre annotations on {apart} are not supported yet"))
        } else {
            match (frames.get(&mark.view), &resolved) {
                (Some((frame, at)), Ok(found)) => match found.get(i) {
                    Some(found) => match (found.centre, found.projected_radii_mm) {
                        (Some(centre), Some(radii)) => {
                            // The edge it lies along, on paper; one lost or not a line there leaves it on the sheet's axes.
                            let along = match &found.along {
                                Some(Ok(ends)) => Some(ends.map(|end| frame.to_paper(end) + *at)),
                                _ => None,
                            };
                            let (centre, radii) = (frame.to_paper(centre) + *at, radii.map(|r| r * frame.scale().factor()));
                            group_ends(mark.id, centre, radii, mark.ends(), line_group, iso, &style, along).map_err(|e| e.to_string())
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
            whole: None,
        });
    }
    for (i, line) in lines.into_iter().enumerate() {
        let (apart, line_group, iso) =
            view_info.get(&line.view).copied().unwrap_or((None, Pens::new(drawing.line_group, drawing.line_weights), false));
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
            whole: None,
        });
    }
    let wanted_circles: Vec<_> = circles.iter().map(|circle| circle.id).collect();
    let resolved_circles = s.doc.resolve_centre_circles(&s.model, drawing, &wanted_circles);
    for (i, circle) in circles.into_iter().enumerate() {
        let (apart, line_group, iso) =
            view_info.get(&circle.view).copied().unwrap_or((None, Pens::new(drawing.line_group, drawing.line_weights), false));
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
                            circle_group(circle, paper(round.centre), round.radius_mm * scale, &holes, line_group, iso).map_err(|e| e.to_string())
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
            whole: None,
        });
    }
    for (id, (frame, at)) in frames {
        let iso = view_info.get(id).is_some_and(|&(_, _, iso)| iso);
        match view_automatic(s, drawing, *id, (frame, *at), shown, &style, iso) {
            Ok(drawn) => groups.extend(drawn.into_iter().map(|drawn| drawn.mark)),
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

/// The windows of the detail and cropped views among `frames`, in the sheet coordinates the marks
/// are built in: each view's region on the plane it draws, through its frame, moved as its marks are.
fn detail_windows(drawing: &Drawing, frames: &BTreeMap<u64, (ViewFrame, Vec2)>) -> BTreeMap<u64, Shape> {
    use solidcraft_doc::drawing::view::ViewKind;
    let mut out = BTreeMap::new();
    for (id, (frame, at)) in frames {
        let Some(region) = drawing
            .view(*id)
            .filter(|view| matches!(view.kind, ViewKind::Detail { .. } | ViewKind::Section { .. }))
            .and_then(|_| drawing.resolve_view(*id).ok())
            .and_then(|view| view.region())
        else {
            continue;
        };
        out.insert(*id, window_moved(crate::drawing_view::detail_window(&region, frame), *at));
    }
    out
}

/// `window` moved `by`, as its view is moved on the sheet.
fn window_moved(window: Shape, by: Vec2) -> Shape {
    match window {
        Shape::Circle { centre, radius } => Shape::Circle { centre: centre + by, radius },
        Shape::Rectangle(b) => Shape::Rectangle(Aabb2 { min: b.min + by, max: b.max + by }),
    }
}

/// A detail or cropped view's centre marks and lines cut to its window, as its lines are: what lies outside
/// is not drawn, and a mark wholly outside draws nothing. Feature frames and datum boxes are
/// placed by their owner and kept whole.
fn to_detail_window(windows: &BTreeMap<u64, Shape>, mark: &mut Mark) {
    if !matches!(mark.kind, ObjectKind::CentreMark | ObjectKind::CentreLine) {
        return;
    }
    let (Some(group), Some(window)) = (mark.group.as_ref(), windows.get(&mark.view)) else {
        return;
    };
    let whole = ends(mark).map(|state| CentreState { window: Some(*window), ..state });
    match solidcraft_geom::paper::clip::clipped(group, &detail_window::to_clip(*window)) {
        Ok(cut) if cut.items.is_empty() => mark.group = None,
        Ok(cut) => mark.group = Some(cut),
        Err(e) => {
            mark.group = None;
            mark.why = Some(format!("its detail window can't cut it: {e}"));
        }
    }
    mark.whole = whole;
}

/// One automatic mark, centre line or bolt circle of a view, and the hole centres it marks.
pub(super) struct AutoDrawn {
    pub mark: Mark,
    /// The hole centres it marks that a dimension may end on ([`AutoPoint`]): a cross's own centre,
    /// a hole grid line's two end holes'. None for a bolt circle or a centre line seen from the side,
    /// which mark no one hole.
    pub points: Vec<AutoPoint>,
}

/// A hole centre an automatic mark or hole grid line marks, which a dimension may end on (#32487):
/// where it is, as the mark's strokes are drawn; the rim whose centre it is, as the hole's mark
/// names it; and how far the mark's strokes run from it, so a click on a grid line between its holes
/// picks neither end.
#[derive(Clone, Debug)]
pub(super) struct AutoPoint {
    pub at: Vec2,
    pub rim: ModelEdge,
    pub reach_mm: f64,
}

/// View `id`'s automatic marks, centre lines and bolt circles, through `placed` (its frame, and
/// where its paper origin is moved to), each with the hole centres it marks ([`AutoDrawn`]): the kinds
/// it follows keep them ([`Drawing::auto_kinds`]), and its hidden marks are left out. None when its
/// marks are off, it has no model edges, or no bodies are shown. An error says why it can't be
/// scanned.
fn view_automatic(
    s: &Session,
    drawing: &Drawing,
    id: u64,
    placed: (&ViewFrame, Vec2),
    shown: Option<&std::result::Result<ShownSet, Unmeasured>>,
    style: &CentreStyle,
    iso: bool,
) -> Result<Vec<AutoDrawn>> {
    let (frame, at) = placed;
    let Some(record) = drawing.view(id) else { return Ok(Vec::new()) };
    let Some(rule) = record.centre_marks.as_ref().filter(|_| crate::drawing_view::no_model_edges(record).is_none()) else {
        return Ok(Vec::new());
    };
    let view = drawing.resolve_view(id).map_err(|e| bad(CMD, e.to_string()))?;
    // A saved rule cannot scan a view that draws its parts in another configuration or placement.
    if let Some(apart) = crate::drawing_view::unsupported_centre_view(drawing, id) {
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
    let is_excluded = |sources: &[ModelEdge]| {
        sources.iter().any(|edge| excluded.contains(&(edge.body.clone(), edge.origin_feature, edge.path.clone(), edge.name.clone())))
    };
    let kinds = drawing.auto_kinds(id);
    let line_group = view.pens();
    let cross = |mark: &MarkCandidate| {
        let centre = frame.to_paper(view.basis.to_world(mark.center)) + at;
        let radius = mark.radius * frame.scale().factor();
        let result = group_ends(id, centre, [radius; 2], [style.extension_mm; 4], line_group, iso, style, None);
        let points = mark.sources.first().map(|rim| AutoPoint { at: centre, rim: rim.clone(), reach_mm: radius + style.extension_mm });
        let rim = mark.sources.first().map(|rim| (rim.clone(), false));
        AutoDrawn { mark: automatic(id, result.map_err(|e| e.to_string()), rim), points: points.into_iter().collect() }
    };
    let hidden: Vec<bool> = candidates.iter().map(|mark| is_excluded(&mark.sources)).collect();
    let holes = hole_marks(&candidates, &edges);
    let kept = candidates.iter().zip(&hidden).zip(&holes).filter(|((mark, hidden), hole)| !**hidden && kinds.keeps_mark(mark.radius, **hole));
    let mut out: Vec<AutoDrawn> = kept.map(|((mark, _), _)| cross(mark)).collect();
    // Arcs short of a whole circle, when the kinds take them: never a hole's, so kept as round edges.
    if let Some(least) = kinds.min_arc() {
        let arcs = arc_candidates(&edges, least).map_err(|e| bad(CMD, e.to_string()))?;
        out.extend(arcs.iter().filter(|arc| kinds.keeps_mark(arc.radius, false) && !is_excluded(&arc.sources)).map(cross));
    }
    // The circle through the centres of holes laid evenly round one circle, and the centre lines
    // through the rows and columns of holes laid out as a grid, read from every hole whatever the
    // kinds keep: each stays while any of its holes' marks isn't hidden.
    let shown_hole = |holes: &[usize]| holes.iter().any(|hole| hidden.get(*hole).is_some_and(|hidden| !hidden));
    let circles = if kinds.bolt_circles { bolt_circles(&candidates, &view.basis).map_err(|e| bad(CMD, e.to_string()))?.circles } else { Vec::new() };
    for circle in circles.iter().filter(|circle| shown_hole(&circle.holes)) {
        let centre = frame.to_paper(view.basis.to_world(circle.center)) + at;
        let group = bolt_circle_group(id, centre, circle.diameter / 2.0 * frame.scale().factor(), line_group, iso);
        out.push(AutoDrawn { mark: automatic(id, Ok(group), None), points: Vec::new() });
    }
    if kinds.patterns {
        // A line whose holes all lie on one bolt circle drawn (a square of four) is left to it.
        let on_circle = |holes: &[usize]| circles.iter().any(|circle| holes.iter().all(|hole| circle.holes.contains(hole)));
        for line in grid_lines(&candidates, &view.basis).iter().filter(|line| shown_hole(&line.holes) && !on_circle(&line.holes)) {
            let [a, b] = line.ends.map(|end| frame.to_paper(view.basis.to_world(end)) + at);
            // Past each end hole's rim by the style's extension, as the hole's own mark reaches.
            let reach = line.radii.map(|radius| radius * frame.scale().factor() + style.extension_mm);
            let drawn = drawing_centre_mark::centre_line_ends(a, b, reach).map(|segment| Group {
                object: id,
                kind: ObjectKind::CentreMark,
                items: vec![stroke(segment, line_group, iso)],
            });
            // Each end is the centre of the hole on it, the nearest of the line's.
            let end_hole = |end: Vec2| {
                line.holes.iter().filter_map(|hole| candidates.get(*hole)).min_by(|p, q| p.center.dist(end).total_cmp(&q.center.dist(end)))
            };
            let points = line
                .ends
                .iter()
                .zip([a, b])
                .zip(reach)
                .filter_map(|((end, at), reach_mm)| Some(AutoPoint { at, rim: end_hole(*end)?.sources.first()?.clone(), reach_mm }));
            out.push(AutoDrawn { mark: automatic(id, drawn.map_err(|e| e.to_string()), None), points: points.collect() });
        }
    }
    // The centre line of each round feature the view sees from the side, kept unless one of its
    // rims is excluded.
    if kinds.axes {
        for line in lines.iter().filter(|line| !is_excluded(&line.sources)) {
            let [a, b] = line.ends.map(|end| frame.to_paper(end) + at);
            let drawn = drawing_centre_mark::centre_line(a, b, style.extension_mm).map(|segment| Group {
                object: id,
                kind: ObjectKind::CentreMark,
                items: vec![stroke(segment, line_group, iso)],
            });
            let rim = line.sources.first().map(|rim| (rim.clone(), true));
            out.push(AutoDrawn { mark: automatic(id, drawn.map_err(|e| e.to_string()), rim), points: Vec::new() });
        }
    }
    Ok(out)
}

/// View `id`'s automatic marks, lines and bolt circles as the sheet draws them through `frame`,
/// centred on the view, each with the hole centres it marks ([`view_automatic`]): those a detail view's
/// window leaves nothing of, or that fail, left out. For picking one on the sheet.
pub(super) fn view_automatic_drawn(
    s: &Session,
    drawing: &Drawing,
    id: u64,
    frame: &ViewFrame,
    shown: &std::result::Result<ShownSet, Unmeasured>,
) -> Result<Vec<AutoDrawn>> {
    let mut drawn = view_automatic(s, drawing, id, (frame, Vec2::ZERO), Some(shown), &drawing.centre_style(), iso_view(drawing, id))?;
    let windows = detail_windows(drawing, &BTreeMap::from([(id, (*frame, Vec2::ZERO))]));
    for one in &mut drawn {
        to_detail_window(&windows, &mut one.mark);
    }
    drawn.retain(|one| one.mark.group.is_some());
    Ok(drawn)
}

/// Whether view `id`'s sheet is an ISO A sheet, whose centre lines are drawn to ISO 128.
fn iso_view(drawing: &Drawing, id: u64) -> bool {
    drawing.view(id).and_then(|view| drawing.sheets.iter().find(|sheet| sheet.id == view.sheet)).is_some_and(|sheet| is_iso_a_sheet(sheet))
}

/// The rims of each automatic mark and centre line view `id` can draw, whatever its kinds keep and
/// before exclusions: arcs short of a whole circle too. What an exclusion may name.
pub(super) fn excludable(s: &Session, id: u64) -> Result<Vec<Vec<ModelEdge>>> {
    let Some((edges, marks, lines)) = scanned(s, id)? else { return Ok(Vec::new()) };
    let arcs = arc_candidates(&edges, 0.0).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(marks.into_iter().chain(arcs).map(|mark| mark.sources).chain(lines.into_iter().map(|line| line.sources)).collect())
}

fn automatic(view: u64, result: std::result::Result<Group, String>, rim: Option<(ModelEdge, bool)>) -> Mark {
    let (group, why) = match result {
        Ok(group) => (Some(group), None),
        Err(why) => (None, Some(why)),
    };
    Mark { object: view, view, kind: ObjectKind::CentreMark, group, why, fonts: Vec::new(), pending: false, rim, whole: None }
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
            whole: None,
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
        whole: None,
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
        whole: None,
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
        whole: None,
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
    Ok(scanned(s, id)?.map_or_else(Default::default, |(_, marks, lines)| (marks, lines)))
}

/// [`scan`] of saved view `id`, with its circular edges; none when it has no model edges or no
/// bodies are shown.
fn scanned(s: &Session, id: u64) -> Result<Option<(Vec<CircularEdge>, Vec<MarkCandidate>, Vec<LineCandidate>)>> {
    let drawing = s.drawing(CMD)?;
    if drawing.view(id).and_then(crate::drawing_view::no_model_edges).is_some() {
        return Ok(None);
    }
    let view = drawing.resolve_view(id).map_err(|e| bad(CMD, e.to_string()))?;
    if let Some(apart) = crate::drawing_view::unsupported_centre_view(drawing, id) {
        return Err(bad(CMD, apart_why(apart)));
    }
    let copy = (!s.pending_moves.is_empty()).then(|| super::designed(s));
    let shown = match drawing_view::shown(copy.as_ref().unwrap_or(s)) {
        Ok(shown) => shown,
        Err(Unmeasured::NoBodies) => return Ok(None),
        Err(why) => return Err(bad(CMD, format!("cannot scan shown bodies: {}", why.name()))),
    };
    scan(&shown.of_view(&drawing_view::DrawnView::new(s, view.clone())), &view).map(Some)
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
            Some(cut) => found = cut_circles(found, body, cut, &view.basis)?,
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

/// The circles that a section showing its cut faces alone marks, of `found`, the circular edges of `body`
/// on its plane `basis`: those in the cutting plane, and every round wall the plane runs through, as the
/// circle the cut leaves of it (a countersink's at that height, not a rim's). The wall's rims name it.
fn cut_circles(found: Vec<CircularEdge>, body: &ModelBody, cut: &Cut, basis: &Plane) -> Result<Vec<CircularEdge>> {
    let Some(on) = cut.line.points().first().map(|point| basis.height(cut.parent.to_world(*point))) else { return Ok(Vec::new()) };
    let walls: BTreeSet<u32> = found.iter().flat_map(|edge| edge.faces.iter().copied()).collect();
    let circles = circles_across(body, &basis.offset(on), &walls).map_err(|e| bad(CMD, e.to_string()))?;
    let across = |edge: CircularEdge| {
        if (edge.depth - on).abs() <= ON_CUT_MM {
            return vec![edge];
        }
        let cut = edge.faces.iter().filter_map(|face| circles.get(face));
        cut.map(|&(center, radius)| CircularEdge { center, radius, ..edge.clone() }).collect()
    };
    Ok(found.into_iter().flat_map(across).collect())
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

/// The plain cross, as a drawing with no centre style of its own draws it: [`group_ends`] with every
/// arm `overshoot` past the circle, for the tests that build a mark alone.
#[cfg(test)]
pub(super) fn group(id: u64, centre: Vec2, radius: f64, overshoot: f64, line_group: impl Into<Pens>, iso: bool) -> Result<Group> {
    group_ends(id, centre, [radius; 2], [overshoot; 4], line_group, iso, &CentreStyle::DEFAULT, None)
}

/// The common paper construction for manual and automatic marks: each arm its own overshoot, in
/// [`ARMS`] order (a manual mark's [`CentreMark::ends`]), in the drawing's centre `style`
/// ([`drawing_centre_mark::projected_styled_strokes`]). A manual mark that lies along an edge, whose ends on
/// paper are `along`, is turned to lie along it ([`drawing_centre_mark::projected_turned_strokes`]).
///
/// [`CentreMark::ends`]: solidcraft_doc::drawing::centre_mark::CentreMark::ends
fn group_ends(
    id: u64,
    centre: Vec2,
    radii: [f64; 2],
    overshoot: [f64; 4],
    line_group: impl Into<Pens>,
    iso: bool,
    style: &CentreStyle,
    along: Option<[Vec2; 2]>,
) -> Result<Group> {
    let line_group = line_group.into();
    let (gap, mark) = (style.gap_mm, style.mark_mm);
    let lines = match along {
        Some(along) => drawing_centre_mark::projected_turned_strokes(centre, radii, overshoot, gap, mark, along),
        None => drawing_centre_mark::projected_styled_strokes(centre, radii, overshoot, gap, mark),
    }
    .map_err(|e| bad(CMD, e.to_string()))?;
    let items = lines.into_iter().map(|line| stroke(line, line_group, iso)).collect();
    Ok(Group { object: id, kind: ObjectKind::CentreMark, items })
}

/// The strokes `mark`'s group draws before gaps are cut, when each is one straight piece.
fn straight(mark: &Mark) -> Option<Vec<(Vec2, Vec2)>> {
    use solidcraft_kernel::api::record::Seg2;
    let line = |item: &Item| match item {
        Item::Stroke { path, .. } => match path.as_slice() {
            [Seg2::Line { a, b }] => Some((*a, *b)),
            _ => None,
        },
        _ => None,
    };
    mark.group.as_ref()?.items.iter().map(line).collect()
}

/// The four arms of a centre mark drawn as `lines` ([`straight`]), in [`ARMS`] order: the outer end of
/// each, then the end it is drawn from. None for a mark not drawn whole.
fn arms(lines: &[(Vec2, Vec2)]) -> Option<[(Vec2, Vec2); 4]> {
    match *lines {
        // The cross: from the -x end to the +x end, then from -y to +y ([`drawing_centre_mark::strokes_ends`]).
        [(nx, px), (ny, py)] => Some([(px, nx), (py, ny), (nx, px), (ny, py)]),
        // A cross with a gap: its four arms first, each from its inner end out to the end a grip drags,
        // then its small cross if it has one ([`drawing_centre_mark::styled_strokes`]).
        [(px_in, px), (py_in, py), (nx_in, nx), (ny_in, ny), ref small @ ..] if matches!(small.len(), 0 | 2) => {
            Some([(px, px_in), (py, py_in), (nx, nx_in), (ny, ny_in)])
        }
        _ => None,
    }
}

/// Where the arms of a centre mark, manual or automatic, cross: the middle of what it marks, however
/// long each arm is, with a gap or without, and turned along an edge or not. None for any other
/// annotation, and for a mark not drawn whole.
pub(super) fn middle(mark: &Mark) -> Option<Vec2> {
    if mark.kind != ObjectKind::CentreMark {
        return None;
    }
    let [(px, _), (py, _), (nx, _), (ny, _)] = arms(&straight(mark)?)?;
    cad_geom::line_pair::crossing([nx, px], [ny, py], solidcraft_geom::LINEAR_TOL).ok()
}

/// The ends of a manual centre mark's arms, or of a centre line, where `mark`'s group draws them
/// before gaps are cut, in its record's order: for the grips that drag them on the sheet. For a
/// pitch circle, the ways of its radial lines instead, in its holes' order. One its view's window cuts
/// keeps the ends it has without the window, with the window beside them. None for an automatic mark or
/// a GD&T frame.
pub(super) fn ends(mark: &Mark) -> Option<CentreState> {
    if mark.object == mark.view {
        return None;
    }
    if let Some(whole) = &mark.whole {
        return Some(whole.clone());
    }
    // A pitch circle: its two round halves first, then one radial line per hole ([`circle_group`]).
    let arc_centre = |item: &Item| match item {
        Item::Stroke { path, .. } => match path.as_slice() {
            [Seg2::Arc { center, .. }] => Some(*center),
            _ => None,
        },
        _ => None,
    };
    let items = &mark.group.as_ref()?.items;
    if let Some(centre) = items.first().and_then(arc_centre) {
        let way = |item: &Item| match item {
            Item::Stroke { path, .. } => path.first().and_then(|seg| cad_geom::circle_points::way_to(centre, seg.point_at(0.5))),
            _ => None,
        };
        let rays = items.iter().filter(|item| arc_centre(item).is_none()).map(way).collect::<Option<_>>()?;
        return Some(CentreState { object: mark.object, kind: mark.kind, ends: Vec::new(), rays, window: None });
    }
    let lines = straight(mark)?;
    let end = |key, end_mm, from_mm| CentreEnd { key, end_mm, from_mm };
    let ends = match (mark.kind, lines.as_slice()) {
        (ObjectKind::CentreMark, lines) => ARMS.into_iter().zip(arms(lines)?).map(|(key, (end_mm, from_mm))| end(key, end_mm, from_mm)).collect(),
        (ObjectKind::CentreLine, &[(a, b)]) => {
            let [past_a, past_b] = ENDS;
            vec![end(past_a, a, b), end(past_b, b, a)]
        }
        _ => return None,
    };
    Some(CentreState { object: mark.object, kind: mark.kind, ends, rays: Vec::new(), window: None })
}

/// A pitch circle on paper ([`drawing_centre_mark::pitch_circle`]): its two halves chain-dashed as
/// a bolt circle's are, and a centre line through each hole, from the circle's centre when `circle`
/// says so. Points and radii are paper mm.
fn circle_group(circle: &CentreCircle, centre: Vec2, radius: f64, holes: &[(Vec2, f64)], line_group: impl Into<Pens>, iso: bool) -> Result<Group> {
    let pens = line_group.into();
    let (halves, mut lines) = drawing_centre_mark::pitch_circle(centre, radius, holes, circle.overshoot_mm).map_err(|e| bad(CMD, e.to_string()))?;
    if circle.from_centre {
        drawing_centre_mark::start_at(centre, &mut lines);
    }
    let (d, line_group) = (pens.width_mm(Pen::Centre), pens.group);
    let round = halves.map(|half| Item::Stroke {
        path: vec![half],
        closed: false,
        width_mm: d,
        pattern: Some(chain(radius * std::f64::consts::PI, line_group, iso)),
    });
    let items = round.into_iter().chain(lines.into_iter().map(|line| stroke(line, pens, iso))).collect();
    Ok(Group { object: circle.id, kind: ObjectKind::CentreLine, items })
}

/// The pitch circle of a bolt pattern as a chain-dashed stroke of two half circles, `radius`
/// paper millimetres about `centre`, each with a long dash centred at its middle. A radius that is
/// not finite and positive has no strokes.
pub(super) fn bolt_circle_group(id: u64, centre: Vec2, radius: f64, line_group: impl Into<Pens>, iso: bool) -> Group {
    use std::f64::consts::PI;
    let pens = line_group.into();
    let (d, line_group) = (pens.width_mm(Pen::Centre), pens.group);
    let mut items = Vec::new();
    if centre.is_finite() && radius.is_finite() && radius > 0.0 {
        for start in [0.0, PI] {
            let arc = solidcraft_kernel::api::record::Seg2::Arc { center: centre, radius, start, sweep: PI };
            items.push(Item::Stroke { path: vec![arc], closed: false, width_mm: d, pattern: Some(chain(radius * PI, line_group, iso)) });
        }
    }
    Group { object: id, kind: ObjectKind::CentreMark, items }
}

pub(super) fn stroke(line: cad_values::Seg2, pens: Pens, iso: bool) -> Item {
    let (a, b) = (line.start(), line.end());
    let length = solidcraft_feature_drawing::ops::paper_gaps::straight_length([a.x, a.y], [b.x, b.y]);
    let (d, line_group) = (pens.width_mm(Pen::Centre), pens.group);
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
