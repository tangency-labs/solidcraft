//! Which way the sheets of a Midsurface face, when an open compares its rebuild with the model another
//! build saved ([`super::open_saved_model`], #42580). A sheet turned over has the same shape, but an
//! offset or a thicken made from it goes to the other side. A Midsurface saved before its feature kept
//! the sides ([`solidcraft_doc::midsurface::SheetSide`]) says nothing of them itself; the model in the
//! file does. Where the rebuild turned a sheet over, the saved sides go into the feature and it is
//! built again with the steps after it, as part of opening the design: no undo step. A Midsurface whose
//! sheets face as they were saved is left as it is, and one with saved sides is never changed here.

use cad_values::Vec3;
use solidcraft_doc::{Document, FeatureKind, Model, ModelBody, ModelState, SavedModel, midsurface_sides_turned, midsurface_turned_over};

use super::open_saved_model::difference;
use crate::Session;

/// Whether a Midsurface of `doc` was saved without the sides of its sheets.
pub(super) fn any_unsaid(doc: &Document) -> bool {
    doc.features.iter().any(|f| unsaid(&f.kind))
}

fn unsaid(kind: &FeatureKind) -> bool {
    matches!(kind, FeatureKind::SurfaceMidsurface { sheet_sides, .. } if sheet_sides.is_empty())
}

/// A Midsurface and its bodies whose sheets are turned over, with a point inside each.
type Turned<'a> = (u64, Vec<(&'a ModelBody, Vec<Vec3>)>);

/// The Midsurfaces of `doc` whose sheets face another way in its rebuild `model`, `end` its last state, than
/// `saved` shows. As the feature left its sheets, where the file kept that state, else as the design ends:
/// one the file shows in neither is not told. None where the work was stopped.
fn turned<'a>(doc: &Document, model: &'a Model, end: &'a ModelState, saved: &SavedModel) -> Vec<Turned<'a>> {
    let features: Vec<u64> = doc.features.iter().filter(|f| unsaid(&f.kind)).map(|f| f.id).collect();
    if features.is_empty() || saved.is_unchecked() {
        return Vec::new();
    }
    let (Ok(states), Ok(last)) = (saved.states_after(), saved.final_state()) else { return Vec::new() };
    let steps = saved.records.get("features").and_then(serde_json::Value::as_array);
    let kept = |id: u64| {
        let at = steps?.iter().position(|step| step.get("id").and_then(serde_json::Value::as_u64) == Some(id))?;
        states.get(at)?.as_deref()
    };
    let over = |id: u64| {
        let compared = match (kept(id), model.result(id)) {
            (Some(was), Some(result)) => (was, &*result.state),
            _ => (&*last, end),
        };
        midsurface_turned_over(model, id, compared, |was, now| difference(was, Some(now)).is_none()).map(|over| (id, over))
    };
    let all: Result<Vec<Turned<'a>>, _> = features.into_iter().map(over).collect();
    all.unwrap_or_default().into_iter().filter(|(_, over)| !over.is_empty()).collect()
}

/// Whether [`keep_sheet_sides`] has something to do. It builds nothing.
pub(super) fn face_another_way(doc: &Document, model: &Model, saved: &SavedModel) -> bool {
    !turned(doc, model, &model.state(), saved).is_empty()
}

/// Save the sides `saved` shows in each Midsurface of the design `s`, just rebuilt, whose sheets came
/// out facing another way, and build it again. Returns what to say, a line for each.
pub(super) fn keep_sheet_sides(s: &mut Session, saved: &SavedModel) -> Vec<String> {
    let end = s.model.state();
    let sides = |(id, over)| {
        let (sides, pairs) = midsurface_sides_turned(&s.doc, &s.model, id, over).ok()?;
        (pairs > 0).then_some((id, sides, pairs))
    };
    let turned: Vec<_> = turned(&s.doc, &s.model, &end, saved).into_iter().filter_map(sides).collect();
    if turned.is_empty() {
        return Vec::new();
    }
    let clean = !s.document_differs();
    let mut said = Vec::new();
    for (id, sides, pairs) in turned {
        if let Some(f) = s.doc_mut().feature_mut(id)
            && let FeatureKind::SurfaceMidsurface { sheet_sides, .. } = &mut f.kind
        {
            *sheet_sides = sides;
            let sheets = if pairs == 1 { "a sheet".to_string() } else { format!("{pairs} sheets") };
            said.push(format!(
                "{}: this version of SolidCraft built {sheets} facing the other way than in the saved design. They face as saved again, and saving the design keeps that",
                f.name
            ));
        }
    }
    s.refresh();
    if s.read_only && clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    said
}
