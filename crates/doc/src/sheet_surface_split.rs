//! Part of the folding engine, which makes the solid from the flat. #6748 rules that out and
//! replaces it. Fix bugs here, but don't copy it or build new features on it: see
//! `.agents/skills/solidcraft-sheet-engine/SKILL.md`.
//!
//! A plane can divide a sheet directly. Clip each panel in its own chart
//! and rebuild the two sheets. A cut held across the entire flat would also
//! cut away material added by a later flange on the split edge.

use crate::lineage::{SheetBefore, Traced, sheet_lineage};
use crate::sheet::FlatWork;
use crate::{DocError, ModelBody, Result, SurfaceSheet};
use cad_values::Plane;
use solidcraft_feature_sheet_metal::{Surface, split};
use solidcraft_kernel::{BoolOp, planar_regions_boolean_with_history};

pub(crate) struct Halves {
    pub bodies: Vec<Traced>,
    pub sheets: Box<[SurfaceSheet; 2]>,
    pub gap: f64,
}

/// Keep the ordinary solid split for tools which do not pass through every
/// panel and for details whose placement would need to be partitioned.
pub(crate) fn by_plane(sheet: &SurfaceSheet, source: &ModelBody, plane: &Plane) -> Result<Option<Halves>> {
    // A Move cached by an older build can predate the placement of
    // panel charts. Using those charts could put back the original stock.
    if source.sketch_frames.is_none() && source.support_frame.is_some() {
        return Err(DocError::Invalid("Recompute the earlier Move before splitting this sheet.".into()));
    }
    if sheet.altered_by.is_some()
        || sheet.scaled.is_some()
        || !sheet.sheet.cuts.is_empty()
        || !sheet.sheet.corners.is_empty()
        || !sheet.junctions.is_empty()
        || !sheet.kept_ends.is_empty()
        || !sheet.torn.is_empty()
        || !sheet.loose.is_empty()
        || !sheet.recesses.is_empty()
        || !sheet.pockets.is_empty()
        || !sheet.bores.is_empty()
        || !sheet.countersinks.is_empty()
        || !sheet.perforations.is_empty()
        || !sheet.hardware.is_empty()
        || !sheet.labels.is_empty()
        || !sheet.beads.is_empty()
        || sheet.regions.len() != 1
        || sheet.sheet.panels.iter().any(|p| !matches!(p.surface, Surface::Plane))
    {
        return Ok(None);
    }
    let dev = sheet.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
    let frames = crate::sheet_surface_cuts::frames(sheet, &dev)?;
    let frame = |i: usize| frames.get(i).copied().flatten();
    let mut sheets = Box::new([sheet.clone(), sheet.clone()]);
    let [positive, negative] = sheets.as_mut();
    for ((joint, a), b) in sheet.sheet.joints.iter().zip(&mut positive.sheet.joints).zip(&mut negative.sheet.joints) {
        let Some(halves) = frame(joint.a.panel).and_then(|at| split::bend_halves(joint, &at, plane)) else {
            return Ok(None);
        };
        [*a, *b] = halves;
    }
    let mut work = FlatWork::new();
    let mut gap = 0.0_f64;
    for (i, panel) in sheet.sheet.panels.iter().enumerate() {
        let Some((masks, distance)) = frame(i).and_then(|at| split::panel_halves(&panel.region, &at, sheet.thickness, plane)) else {
            return Ok(None);
        };
        gap = gap.max(distance);
        for (out, mask) in sheets.iter_mut().zip(masks) {
            let result =
                planar_regions_boolean_with_history(std::slice::from_ref(&panel.region), std::slice::from_ref(&mask), BoolOp::Intersect, 1e-7)?;
            if result.len() != 1 {
                return Ok(None);
            }
            let mut clipped = crate::sheet_surface::compose_regions(result, &[sheet.panel_origins(i)], &[], &mut work);
            let Some((region, origins)) = clipped.geometry.pop().zip(clipped.origins.pop()) else {
                return Ok(None);
            };
            out.set_panel_region(i, region, origins)?;
        }
    }
    let mut bodies = Vec::with_capacity(2);
    for out in sheets.iter_mut() {
        let body = out.build()?;
        if body.shell_count() != 1 || out.regions.len() != 1 {
            return Ok(None);
        }
        let lineage = sheet_lineage(Some(SheetBefore::found(source, &sheet.parts)), out, &body);
        bodies.push(Traced { body, lineage, recipe: None });
    }
    Ok(Some(Halves { bodies, sheets, gap }))
}

/// The original body keeps its placement by name. The added body takes the
/// placement into its geometry, so move the second sheet and frames too.
pub(crate) fn attach(
    st: &mut crate::ModelState,
    index: usize,
    [first, mut second]: [SurfaceSheet; 2],
    [kept, added]: [usize; 2],
    offset: Option<&crate::Mat>,
) -> Result<()> {
    let count = st.bodies.len();
    let added_body = st.bodies.get_mut(added).ok_or(DocError::Missing { what: "body", index: added, count })?;
    second.body.clone_from(&added_body.name);
    if let Some(m) = offset {
        second = second.copied(&added_body.name, m).ok_or_else(|| DocError::Invalid("invalid split sheet placement".into()))?;
        for frame in second.frames.iter_mut().flatten() {
            *frame = crate::eval::placed_plane(m, frame)?;
        }
    }
    added_body.sketch_frames = Some(std::sync::Arc::new(second.frames.clone()));
    let kept_body = st.bodies.get_mut(kept).ok_or(DocError::Missing { what: "body", index: kept, count })?;
    kept_body.sketch_frames = Some(std::sync::Arc::new(first.frames.clone()));
    st.surface_sheets.set(index, first);
    st.surface_sheets.push(second);
    Ok(())
}
