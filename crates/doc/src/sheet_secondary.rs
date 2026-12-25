//! Secondary Operations (#35112): where a body's sheet metal ends. The features after it are done
//! to the formed part, as in the shop: a weld ground flush, a rounded edge, a hole drilled once
//! the part is bent. The body takes them as any solid does, whatever its flat could hold, and its
//! flat pattern, DXF and bend table are those of the sheet before it.
//!
//! While such a feature runs, the finished sheets are out of the model it works on
//! ([`set_aside`]), so that no tool needs a rule of its own for them, and they are put back after
//! it ([`put_back`]).

use std::sync::Arc;

use crate::{BodyName, DocError, Document, Feature, FeatureKind, ModelState, Operation, Result, SurfaceSheet};

/// Ends the sheet metal part of `body` at feature `f`.
pub(crate) fn begin(f: &Feature, st: &mut ModelState, doc: &Document, body: &BodyName) -> Result<()> {
    let i = st.surface_sheets.iter().position(|s| s.body == *body).ok_or_else(|| DocError::Invalid(crate::sheet::not_sheet_metal(body.as_ref())))?;
    let Some(sheet) = st.surface_sheets.get_mut(i) else { return Ok(()) };
    if let Some(at) = sheet.secondary {
        let first = doc.feature(at).map_or("a feature", |g| g.name.as_str());
        return Err(DocError::Invalid(format!("`{body}` ends its sheet metal at {first} already")));
    }
    if sheet.unfolded {
        return Err(DocError::Invalid(format!("`{body}` is laid flat: refold it before Secondary Operations, which are done to the formed part")));
    }
    if let Some(earlier) = &sheet.altered_by {
        return Err(DocError::Invalid(format!(
            "{earlier} changed `{body}` in a way its flat pattern can't hold: put Secondary Operations before {earlier}"
        )));
    }
    sheet.secondary = Some(f.id);
    Ok(())
}

/// What a feature of this kind finds of the finished sheets.
#[derive(PartialEq)]
enum Finds {
    /// Them as they are: a sheet metal feature, refused where it changes one; what moves whole
    /// bodies, or changes none.
    Sheets,
    /// Them to copy with their bodies.
    Copies,
    /// Their bodies alone, solids as any other.
    Solids,
}

fn finds(kind: &FeatureKind) -> Finds {
    match kind {
        k if k.is_sheet() || k.is_construction() => Finds::Sheets,
        FeatureKind::Sketch { .. }
        | FeatureKind::Move { .. }
        | FeatureKind::Align { .. }
        | FeatureKind::BodyTransfer { .. }
        | FeatureKind::CapturePosition { .. } => Finds::Sheets,
        FeatureKind::Pattern { bodies, .. } | FeatureKind::Mirror { bodies, .. } if !bodies.is_empty() => Finds::Copies,
        _ => Finds::Solids,
    }
}

/// Takes the finished sheets out of the model feature `f` starts from.
pub(crate) fn set_aside(st: &mut ModelState, f: &Feature) {
    if st.surface_sheets.iter().any(|s| s.secondary.is_some()) && finds(&f.kind) == Finds::Solids {
        st.surface_sheets.retain(|s| s.secondary.is_none());
    }
}

/// Puts the finished sheets of `before` back in their places in the model feature `f` made of it,
/// and returns those `f` cut through (`cuts`: `f` takes material away): their flat patterns don't
/// show it. A sheet whose body is gone is gone with it.
///
/// # Errors
/// A sheet metal feature changed one.
pub(crate) fn put_back(doc: &Document, before: &ModelState, after: &mut ModelState, f: &Feature, cuts: bool) -> Result<Vec<String>> {
    let finished = |s: &&Arc<SurfaceSheet>| s.secondary.is_some();
    if !before.surface_sheets.shared().any(|s| finished(&s)) {
        return Ok(Vec::new());
    }
    let finds = finds(&f.kind);
    if finds == Finds::Sheets {
        let kept = |s: &&Arc<SurfaceSheet>| !f.kind.is_sheet() || after.surface_sheets.shared().any(|now| now == *s);
        let Some(sheet) = before.surface_sheets.shared().filter(finished).find(|s| !kept(s)) else { return Ok(Vec::new()) };
        let end = sheet.secondary.and_then(|at| doc.feature(at)).map_or("Secondary Operations", |g| g.name.as_str());
        return Err(DocError::Invalid(format!("the sheet metal of `{}` ends at {end}: put {} before it", sheet.body, f.name)));
    }
    let mut through = Vec::new();
    let mut made: Vec<Arc<SurfaceSheet>> = after.surface_sheets.shared().cloned().collect();
    let mut sheets = Vec::with_capacity(made.len() + 1);
    for old in before.surface_sheets.shared() {
        if !finished(&old) {
            sheets.extend(made.iter().position(|s| s.body == old.body).map(|i| made.remove(i)));
            continue;
        }
        made.retain(|s| s.body != old.body);
        let (Some(was), Some(now)) = (before.body(&old.body), after.body(&old.body)) else { continue };
        let mut sheet = old.clone();
        if !now.body.same_shape(&was.body) {
            // What it said of its body's faces no longer holds.
            let changed = Arc::make_mut(&mut sheet);
            changed.parts.clear();
            if cuts {
                crate::sheet_surface_perforation::lose_holes(changed, &now.body);
            }
            if cuts && crate::sheet_surface_cuts::goes_through(&sheet, &was.body, &now.body) {
                through.push(sheet.body.clone());
            }
        }
        sheets.push(sheet);
    }
    after.surface_sheets = sheets.into_iter().chain(made).collect();
    Ok(through)
}

/// Whether a feature after the one at `at` in `doc`'s timeline shapes a body it doesn't make: a
/// Secondary Operations with none after it changes nothing.
pub(crate) fn needed(doc: &Document, at: usize) -> bool {
    doc.features.iter().skip(at + 1).any(|g| {
        !g.suppressed
            && finds(&g.kind) == Finds::Solids
            && !matches!(g.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. } | FeatureKind::NewerFileFeature { .. })
            && crate::eval::feature_operation(g) != Some(Operation::NewBody)
    })
}
