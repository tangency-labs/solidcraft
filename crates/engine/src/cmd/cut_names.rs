//! The names of a cut that is made again in front of the steps that use its faces.
//!
//! A Split Body, Solid Sweep or Tab and Slot made now names its faces after the tool body where that
//! stands ([`solidcraft_doc::Feature::tool_faces_where_placed`]). In a design saved before, the later steps,
//! the joints, the coloured faces and the kept measurements hold the names the old cut gave, which can be
//! those of another wall now. Deleting the old cut and making it again would then move such a step to that
//! wall without a message.

use std::collections::BTreeSet;
use std::sync::Arc;

use solidcraft_doc::PicksOff;
use solidcraft_doc::drawing::Drawing;

use crate::Session;

/// Have the new cut `id` name its faces as older builds did, when what uses them (the steps after the
/// history marker, the joints, the coloured faces, the kept measurements) means those names: when the places
/// they were picked at fit the faces they find that way better. Where nothing saved a place, what the drawing
/// dimensions on those faces last read says it. Those of a design made now lie on theirs, and
/// the cut stays as it is.
pub(super) fn follow_later_steps(s: &mut Session, id: u64) {
    let Some(at) = s.doc.feature_index(id).filter(|_| s.doc.feature(id).is_some_and(|f| f.tool_faces_where_placed)) else { return };
    let later = s.doc.features.get(at + 1..).unwrap_or_default();
    let makers = s.model.result(id).map(|r| r.state.moved_tool_makers(id)).unwrap_or_default();
    if makers.is_empty() {
        return;
    }
    let dimensions = dimensions_on(s, &makers);
    let picked = solidcraft_doc::design_names_faces_of(&s.doc, &makers) || later.iter().any(|f| solidcraft_doc::names_faces_of(f, &makers));
    if !picked && dimensions.is_empty() {
        return;
    }
    let off = |where_placed: bool| {
        let mut trial = s.scratch();
        let doc = trial.doc_mut();
        doc.marker = None;
        if let Some(cut) = doc.feature_mut(id) {
            cut.tool_faces_where_placed = where_placed;
        }
        trial.refresh();
        let (vals, _) = trial.doc.param_values();
        let mut off = PicksOff::default();
        for f in trial.doc.features.iter().skip(at + 1).filter(|f| solidcraft_doc::names_faces_of(f, &makers)) {
            solidcraft_doc::named_picks_off(&trial.doc, &vals, &trial.model.state_before(f.id), f, &makers, &mut off);
        }
        solidcraft_doc::design_picks_off(&trial.doc, &trial.model.state(), &makers, &mut off);
        if !off.any() {
            readings_off(&trial, &dimensions, &mut off);
        }
        off
    };
    let now = off(true);
    if now.fits() || !off(false).better_than(&now) {
        return;
    }
    if let Some(cut) = s.doc_mut().feature_mut(id) {
        cut.tool_faces_where_placed = false;
    }
    s.refresh();
}

/// Dimensions of a drawing: of each its id, its view's and what it last read.
type LastRead = (Arc<Drawing>, Vec<(u64, u64, f64)>);

/// The drawing dimensions that measure to a face made by one of `makers`.
fn dimensions_on(s: &Session, makers: &BTreeSet<u64>) -> Vec<LastRead> {
    let of = |drawing: &Arc<Drawing>| {
        let named = drawing.dimensions.iter().filter(|d| solidcraft_doc::dimension_names_faces_of(d, makers));
        let read = named.filter_map(|d| Some((d.id, d.view, s.dimension_values.get(&(drawing.id, d.id)).copied().or(d.last_good)?)));
        (drawing.clone(), read.collect::<Vec<_>>())
    };
    s.doc.drawings.iter().map(of).filter(|(_, read)| !read.is_empty()).collect()
}

/// Add to `off` how far each of `dimensions` reads from what it last read. It saves no point, so this decides
/// only where nothing else does.
fn readings_off(trial: &Session, dimensions: &[LastRead], off: &mut PicksOff) {
    for (drawing, last) in dimensions {
        let records: Vec<(u64, u64)> = last.iter().map(|(id, view, _)| (*id, *view)).collect();
        let read = crate::drawing_view::ViewSessions::new(trial).read_on(drawing, &records, solidcraft_doc::Document::resolve_dimensions);
        let Ok(read) = read else { continue };
        for (r, (.., was)) in read.iter().zip(last) {
            off.add(r.measured.map(|m| (m.value - was).abs()));
        }
    }
}
