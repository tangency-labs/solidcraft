//! The edges of a fillet or chamfer that follows a named selection (`Feature::edge_selection`,
//! #40203): what its evaluation does with those that are gone.

use super::*;

/// Fillet or chamfer `f` with the edges of its named selection that `st`, the model before it,
/// still has, and the warning that says how many it hasn't. `None` when it has them all, so the
/// feature builds as it is. An edge made by the feature itself or by one after it is refused: it
/// is not gone, the feature is before it.
pub(super) fn without_lost_edges(doc: &Document, st: &ModelState, f: &Feature) -> Result<Option<(Feature, String)>> {
    if f.edge_selection.is_none() {
        return Ok(None);
    }
    let lost = lost_blend_picks(doc, st, f)?;
    if lost.is_empty() {
        return Ok(None);
    }
    let place = doc.feature_index(f.id).unwrap_or(doc.features.len());
    for name in lost.iter().filter_map(|i| f.edge_names.get(*i)) {
        if let Some(maker) = later_edge_maker(doc, place, name) {
            return Err(DocError::Invalid(format!(
                "an edge of its named selection is made by `{}`, which is not before this feature in the timeline",
                maker.name
            )));
        }
    }
    let Some((kept, count)) = without(f, &lost) else { return Ok(None) };
    let edges = if count == 1 { "edge" } else { "edges" };
    let warning = if lost.len() == count {
        format!("none of the {count} {edges} in its named selection exists any more, so nothing is changed")
    } else {
        format!("{} of the {count} {edges} in its named selection no longer exist and were skipped", lost.len())
    };
    Ok(Some((kept, warning)))
}

/// Linked fillet or chamfer `f` with the edges `st`, the model before it, still has, as normal
/// picks: what it builds without its link as it did with it. `None` when it has them all, or none.
pub fn edges_still_there(doc: &Document, st: &ModelState, f: &Feature) -> Option<Feature> {
    f.edge_selection.as_ref()?;
    let lost = lost_blend_picks(doc, st, f).ok().filter(|lost| !lost.is_empty())?;
    without(f, &lost).filter(|(_, count)| lost.len() < *count).map(|(kept, _)| kept)
}

/// Fillet or chamfer `f` without its link and its edges at `lost`, and how many edges it had.
fn without(f: &Feature, lost: &[usize]) -> Option<(Feature, usize)> {
    let mut kept = f.clone();
    kept.edge_selection = None;
    drop_at(&mut kept.edge_names, lost);
    drop_at(&mut kept.edge_refs, lost);
    if let FeatureKind::Fillet { edge_radii, .. } = &mut kept.kind {
        drop_at(edge_radii, lost);
    }
    let (FeatureKind::Fillet { edges, .. } | FeatureKind::Chamfer { edges, .. }) = &mut kept.kind else { return None };
    let count = edges.len();
    drop_at(edges, lost);
    Some((kept, count))
}

/// `list` without the entries at `lost` (sorted): a list shorter than the edges loses those it has.
fn drop_at<T>(list: &mut Vec<T>, lost: &[usize]) {
    let mut i = 0usize;
    list.retain(|_| {
        let keep = lost.binary_search(&i).is_err();
        i = i.saturating_add(1);
        keep
    });
}

/// The feature at `place` in the timeline or after it that made a face of the edge called `name`:
/// a feature at `place` cannot use that edge.
pub fn later_edge_maker<'a>(doc: &'a Document, place: usize, name: &str) -> Option<&'a Feature> {
    let makers = edge_maker_ids(name);
    doc.features.iter().skip(place).find(|g| makers.contains(&g.id))
}
