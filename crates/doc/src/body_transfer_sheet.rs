//! World-frame metadata at a timeline body ownership boundary.
use solidcraft_geom::prelude::*;

use crate::{DocError, Mat, ModelState, Result, apply_point, apply_vector};

/// The sheet is stored in the body's own coordinates. Move its charts and
/// face attachments with a rigid edit so a subsequent split clips them at
/// the same position as the solid. The caller handles threads separately.
pub(crate) fn move_surface_sheet(sheets: &mut crate::SurfaceSheets, body: &mut crate::ModelBody, transform: &Mat) -> Result<()> {
    let Some((i, sheet)) = sheets.iter().enumerate().find(|(_, sheet)| sheet.body == body.name) else { return Ok(()) };
    let mut sheet = sheet.copied(&body.name, transform).ok_or_else(|| DocError::Invalid("invalid sheet placement".into()))?;
    for frame in sheet.frames.iter_mut().flatten() {
        *frame = crate::eval::placed_plane(transform, frame)?;
    }
    body.sketch_frames = Some(std::sync::Arc::new(sheet.frames.clone()));
    sheets.set(i, sheet);
    Ok(())
}

pub(crate) fn remap_sheet_metadata(st: &mut ModelState, names: &[String], transform: &Mat) -> Result<()> {
    let sheets = st.surface_sheets.len();
    let runs = st.joint_welds.len();
    if names.len() > 1000
        || sheets.saturating_add(st.threads.len()).saturating_add(runs) > 100_000
        || !transform.iter().flatten().all(|v| v.is_finite())
    {
        return Err(DocError::Invalid("body transfer metadata exceeds its finite processing budget".into()));
    }
    let names: std::collections::BTreeSet<&str> = names.iter().map(String::as_str).collect();
    if !st.surface_sheets.iter().any(|s| names.contains(s.body.as_str()))
        && !st.threads.iter().any(|t| names.contains(t.body.as_str()))
        && !st.joint_welds.iter().any(|w| names.contains(w.plate.as_str()))
    {
        return Ok(());
    }
    if !crate::valid_transfer_matrix(transform) {
        return Err(DocError::Invalid("sheet and thread transfer requires a rigid placement".into()));
    }
    let threads: Vec<_> = st
        .threads
        .iter()
        .enumerate()
        .filter(|(_, t)| names.contains(t.body.as_str()))
        .map(|(i, t)| {
            let point = apply_point(transform, t.axis_point);
            let axis = apply_vector(transform, *t.axis).unit().ok_or_else(|| DocError::Invalid("invalid transferred thread axis".into()))?;
            if !point.is_finite() {
                return Err(DocError::Invalid("invalid transferred thread placement".into()));
            }
            Ok((i, point, axis))
        })
        .collect::<Result<_>>()?;
    // A sheet made from surfaces moves whole: its panels' places and its flat (see
    // `SurfaceSheet::flat`), so every piece of it lies where it did on the moved body.
    let mut moved = Vec::new();
    for sk in st.surface_sheets.iter().filter(|s| names.contains(s.body.as_str())) {
        moved.push(sk.copied(&sk.body, transform).ok_or_else(|| DocError::Invalid("invalid transferred sheet placement".into()))?);
    }
    let moved_folds: Vec<_> = st
        .fold_runs
        .iter()
        .filter(|(_, run)| names.contains(run.body.as_str()))
        .map(|(&id, run)| {
            let a = apply_point(transform, run.a);
            let b = apply_point(transform, run.b);
            let markers = [apply_point(transform, run.markers[0]), apply_point(transform, run.markers[1]), apply_point(transform, run.markers[2])];
            if !a.is_finite() || !b.is_finite() || markers.iter().any(|p| !p.is_finite()) {
                return Err(DocError::Invalid("invalid transferred fold placement".into()));
            }
            Ok((id, a, b, markers))
        })
        .collect::<Result<_>>()?;
    for sk in moved {
        if let Some(i) = st.surface_sheets.iter().position(|s| s.body == sk.body) {
            st.surface_sheets.set(i, sk);
        }
    }
    for (id, a, b, markers) in moved_folds {
        if let Some(run) = st.fold_runs.get_mut(&id) {
            run.a = a;
            run.b = b;
            run.markers = markers;
        }
    }
    for (i, point, axis) in threads {
        if let Some(t) = st.threads.get_mut(i) {
            t.axis_point = point;
            t.axis = axis;
        }
    }
    // A joint plate's weld runs move with its body, as its threads do.
    for w in st.joint_welds.iter_mut().filter(|w| names.contains(w.plate.as_str())) {
        let points: Vec<_> = w.points.iter().map(|p| apply_point(transform, *p)).collect();
        if !points.iter().all(|p| p.is_finite()) {
            return Err(DocError::Invalid("invalid transferred weld run placement".into()));
        }
        w.points = points;
    }
    Ok(())
}
