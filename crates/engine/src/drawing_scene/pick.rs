//! Picking on a sheet: the object, stroke, view line or flat line at a point, and a broken view's
//! break. Part of the sheet scene ([`super`]), split out by job (#34584).

use super::*;

/// The object of `objects`, in paint order, under `point_mm` on paper: of those whose box holds the
/// point within `band_mm`, the smallest, then the topmost. A view's box is its boundary, so one that
/// can't be drawn is still there; a dimension's is round its lines. The sheet's border is never hit.
/// A point or a band that isn't a finite number, or a band below 0, hits nothing. One pass over the
/// objects, cheap enough for every hover.
pub fn hit(objects: &[SheetObject], point_mm: Vec2, band_mm: f64) -> Option<Hit> {
    if !point_mm.is_finite() || !band_mm.is_finite() || band_mm < 0.0 {
        return None;
    }
    let mut found: Option<(f64, Hit)> = None;
    for object in objects.iter().filter(|o| o.kind != ObjectKind::DrawingBorder) {
        let b = object.boundary_mm.unwrap_or(object.bounds_mm);
        if !b.inflated(band_mm).contains(point_mm) {
            continue;
        }
        let size = b.size();
        let area = size.x * size.y;
        // `<=`: of two the same size, the one painted later is on top.
        if found.as_ref().is_none_or(|(smallest, _)| area <= *smallest) {
            let to_edge = [point_mm.x - b.min.x, b.max.x - point_mm.x, point_mm.y - b.min.y, b.max.y - point_mm.y];
            let on_edge = to_edge.iter().any(|gap| gap.abs() <= band_mm);
            found = Some((area, Hit { object: object.object, kind: object.kind, on_edge }));
        }
    }
    found.map(|(_, hit)| hit)
}

/// The stroke of `items` nearest `point_mm`, within `band_mm`, and how far it is: of two as near, the
/// one painted later. Only the pieces whose box reaches the point are measured; pictures, fills and
/// text are passed over. A point that isn't a finite number is near nothing.
pub fn nearest_stroke(items: &[Item], point_mm: Vec2, band_mm: f64) -> Option<(usize, f64)> {
    nearest_indexed_stroke(items.iter().enumerate(), point_mm, band_mm)
}

pub(super) fn nearest_indexed_stroke<'a>(items: impl Iterator<Item = (usize, &'a Item)>, point_mm: Vec2, band_mm: f64) -> Option<(usize, f64)> {
    let mut found: Option<(usize, f64)> = None;
    for (at, item) in items {
        let Item::Stroke { path, .. } = item else { continue };
        for seg in path.iter().filter(|seg| seg.bounds().inflated(band_mm).contains(point_mm)) {
            let distance = seg.point_at(seg.closest_param(point_mm)).dist(point_mm);
            if distance <= band_mm && found.is_none_or(|(_, nearest)| distance <= nearest) {
                found = Some((at, distance));
            }
        }
    }
    found
}

/// The line under `point_mm` on sheet `sheet` of the drawing open, within `band_mm`: in the view
/// [`hit`] there, the nearest of its strokes ([`nearest_stroke`]). The sheet's views out of date are
/// drawn first, as the page draws them ([`step`]), so the line is one the page shows. A view that
/// can't be drawn, or isn't in the scene, has no lines. A view of another configuration evaluates a
/// copy of the design; the design is unchanged.
pub fn line_at(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64) -> Result<Option<LineHit>> {
    line_in(s, sheet, point_mm, band_mm, true)
}

/// [`line_at`] as the sheet shows it now, drawing nothing: a view out of date has no lines until
/// the provider has drawn it beside the window. For a pick that follows the pointer, which must
/// not draw a view on the window's thread each time the pointer moves.
pub fn line_shown_at(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64) -> Result<Option<LineHit>> {
    line_in(s, sheet, point_mm, band_mm, false)
}

/// [`line_at`], drawing the sheet's views out of date first when `draw`, else leaving them out.
pub(super) fn line_in(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64, draw: bool) -> Result<Option<LineHit>> {
    let d = s.drawing(CMD)?.clone();
    let answer = if draw {
        extract(s, sheet)?;
        settle(s, &d);
        extract(s, sheet)?
    } else {
        extract(s, sheet)?
    };
    let views: Vec<SheetObject> = answer.objects.iter().filter(|o| o.kind == ObjectKind::View).copied().collect();
    let Some(view) = hit(&views, point_mm, band_mm).map(|h| h.object) else { return Ok(None) };
    // Following the pointer, a view out of date has no lines until it is drawn beside the window.
    // A drawing held until it is updated draws nothing meanwhile: there, as for a click, the lines
    // picked are those the view shows, of the model as it was.
    let drawing_soon = !draw && !held(s, &d) && answer.stale.contains(&view);
    if drawing_soon || !answer.views.iter().any(|v| v.view == view && v.status == Status::Drawn) {
        return Ok(None);
    }
    let centre = views_on(s, &d, sheet)?.into_iter().find(|(id, ..)| *id == view).map(|(.., centre)| centre);
    let (Some(centre), Some(entry)) = (centre, s.drawing_scenes.views.get(&view)) else { return Ok(None) };
    let Drawn { group: Some(group), owners: Some(owners), .. } = &entry.drawn else { return Ok(None) };
    // The group is centred on the view, as it was drawn.
    // Break marks and section outlines can touch a genuine model edge. Only strokes with a
    // model source compete for a model pick, even when a decoration is painted over that edge.
    let pickable = group.items.iter().enumerate().filter(|(at, _)| owners.items.get(*at).is_some_and(Option::is_some));
    let Some((at, distance_mm)) = nearest_indexed_stroke(pickable, point_mm - centre, band_mm) else { return Ok(None) };
    let Some((body, source)) = owners.items.get(at).copied().flatten().and_then(|(shown, source)| Some((owners.bodies.get(shown)?.clone(), source)))
    else {
        return Ok(None);
    };
    let path = match group.items.get(at) {
        // Moved as the sheet draws it ([`moved`]).
        Some(Item::Stroke { path, .. }) => shifted(path, centre),
        _ => Vec::new(),
    };
    let turn = crate::drawing_dimension_paper::Turn::of(entry.view.rotation);
    Ok(Some(LineHit { view, body, source, distance_mm, path, turn }))
}

/// The place of a flat pattern view's flat under `point_mm` on sheet `sheet` of the drawing open,
/// within `band_mm`: in the view [`hit`] there, when it is a flat pattern view drawn now, the
/// nearest of its body's straight edges, bend lines and round cut-outs, of two as near the first.
/// The sheet's views out of date are drawn first when `draw`, as [`line_at`] draws them.
pub fn flat_line_at(s: &mut Session, sheet: u64, point_mm: Vec2, band_mm: f64, draw: bool) -> Result<Option<FlatHit>> {
    let d = s.drawing(CMD)?.clone();
    let answer = if draw {
        extract(s, sheet)?;
        settle(s, &d);
        extract(s, sheet)?
    } else {
        extract(s, sheet)?
    };
    let views: Vec<SheetObject> = answer.objects.iter().filter(|o| o.kind == ObjectKind::View).copied().collect();
    let Some(view) = hit(&views, point_mm, band_mm).map(|h| h.object) else { return Ok(None) };
    let Some(FlatOf { body, .. }) = d.resolve_view(view).ok().and_then(|resolved| resolved.flat) else { return Ok(None) };
    if !answer.views.iter().any(|v| v.view == view && v.status == Status::Drawn) {
        return Ok(None);
    }
    let centre = views_on(s, &d, sheet)?.into_iter().find(|(id, ..)| *id == view).map(|(.., centre)| centre);
    let (Some(centre), Some(entry)) = (centre, s.drawing_scenes.views.get(&view)) else { return Ok(None) };
    let Some(frame) = entry.drawn.frame else { return Ok(None) };
    let state = s.model.state();
    let Some(sheet_metal) = state.surface_sheets.iter().find(|x| x.body == body).filter(|x| x.flat_matches_body().is_ok()) else { return Ok(None) };
    let flat = FlatFeatures::of(sheet_metal);
    // Each place as the view draws it: its flat point taken through the view's turned basis, as the
    // flat's lines are drawn, then moved as the sheet draws it.
    let on_paper = |p: Vec2| frame.to_paper(p.extend(0.0)) + centre;
    let paper = |shape: FlatShape| match shape {
        FlatShape::Line([a, b]) => Seg2::Line { a: on_paper(a), b: on_paper(b) },
        FlatShape::Circle(c, r) => Seg2::Arc { center: on_paper(c), radius: r * frame.paper_map().scale(), start: 0.0, sweep: std::f64::consts::TAU },
        FlatShape::Point(p) => Seg2::Line { a: on_paper(p), b: on_paper(p) },
    };
    let kinds = [FlatKind::Edge, FlatKind::Bend, FlatKind::Hole];
    let near = flat.places(&kinds).into_iter().map(|(place, shape)| {
        let path = paper(shape);
        let distance_mm = match path {
            Seg2::Arc { center, radius, .. } => (center.dist(point_mm) - radius).abs(),
            _ => path.distance_to(point_mm),
        };
        (distance_mm, place, path)
    });
    let found = near.filter(|(distance, ..)| *distance <= band_mm).min_by(|x, y| x.0.total_cmp(&y.0));
    let turn = crate::drawing_dimension_paper::Turn::of(entry.view.rotation);
    Ok(found.map(|(distance_mm, place, path)| FlatHit { view, body, place, distance_mm, path: vec![path], turn }))
}

/// Read the coordinate frame already used to paint a base view, without reprojecting its model.
pub(super) fn break_frame(s: &Session, drawing: u64, sheet: u64, id: u64) -> Option<BreakFrame> {
    let d = s.drawing(CMD).ok()?;
    let view = d.view(id)?;
    let cache = &s.drawing_scenes;
    if d.id != drawing || cache.drawing != Some(drawing) || view.sheet != sheet || !matches!(view.kind, ViewKind::Base { .. }) {
        return None;
    }
    let found = cache.views.get(&id)?;
    if found.drawn.status != Status::Drawn || found.view.breaks != view.breaks || view.rotation != 0.0 {
        return None;
    }
    let frame = found.drawn.frame?;
    Some(BreakFrame { centre: d.view_centre(id).ok()?, frame, bounds: found.drawn.plane_box?, map: view.break_map(frame.scale()).ok()? })
}

/// Original plane coordinate of a break line picked on this sheet. A gap has no pick.
pub fn break_pick(s: &Session, drawing: u64, sheet: u64, view: u64, point_mm: Vec2, angle_rad: f64) -> Option<f64> {
    let BreakFrame { centre, frame, map, .. } = break_frame(s, drawing, sheet, view)?;
    let point = solidcraft_feature_drawing::view_break::model_point(&frame, map.as_ref(), point_mm - centre).ok()??;
    let coordinate = solidcraft_feature_drawing::view_break::cut_coordinate(angle_rad, point);
    coordinate.is_finite().then_some(coordinate)
}

/// Displayed portions of a pending cut line, clipped to its original view and existing breaks.
pub fn break_marker(s: &Session, drawing: u64, sheet: u64, view: u64, angle_rad: f64, coordinate: f64) -> Vec<[Vec2; 2]> {
    let Some(BreakFrame { centre, frame, bounds, map }) = break_frame(s, drawing, sheet, view) else { return Vec::new() };
    solidcraft_feature_drawing::view_break::marker(&frame, map.as_ref(), bounds, angle_rad, coordinate)
        .unwrap_or_default()
        .into_iter()
        .map(|[a, b]| [a + centre, b + centre])
        .collect()
}
