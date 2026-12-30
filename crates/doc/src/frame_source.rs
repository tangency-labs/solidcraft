//! What a feature with a captured frame ([`crate::Feature::profile_frame`]) reads from another
//! component: the sketch of a constructor, or the bodies and planes of a Boundary Fill.

use crate::{DocError, Document, Feature, FeatureKind, Mat, ModelBody, ModelState, PickedPlacement, PlaneRef, Result};

/// The geometry of another component that a captured frame is measured against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameSource {
    /// The feature that made it; `None` for a component's origin plane.
    pub feature: Option<u64>,
    /// The component that owns it.
    pub component: u64,
}

/// What the frame of a feature of `component` is captured against, with `st` the model the
/// feature starts from. A constructor's sketch, whichever component owns it. For a Boundary Fill,
/// the first of its tools, then of its planes, that another component owns; `None` when its own
/// component owns them all.
pub fn frame_source(doc: &Document, st: &ModelState, component: u64, kind: &FeatureKind) -> Option<FrameSource> {
    if let Some(sketch) = kind.constructor_profile_sketch() {
        return doc.feature(sketch).map(|f| FrameSource { feature: Some(sketch), component: f.component });
    }
    let FeatureKind::BoundaryFill { planes, .. } = kind else { return None };
    let bodies = fill_tools(st, kind)
        .into_iter()
        .filter_map(|t| st.body(&t))
        .map(|b| FrameSource { feature: Some(b.feature), component: doc.model_body_component(b) });
    bodies.chain(planes.iter().filter_map(|p| plane_source(doc, p))).find(|source| source.component != component)
}

/// The tool bodies a Boundary Fill of `st` reads, in its order: those it names, then those of the
/// features it names, as it is built.
pub fn fill_tools(st: &ModelState, kind: &FeatureKind) -> Vec<String> {
    let FeatureKind::BoundaryFill { tools, tool_features, .. } = kind else { return Vec::new() };
    let mut out: Vec<String> = tools.iter().filter(|t| st.body(t).is_some()).map(|t| t.0.clone()).collect();
    for id in tool_features {
        for name in st.feature_body_names(id.0) {
            if !out.iter().any(|o| o == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

/// The component a plane is kept in, for a plane found again in its owner's frame. `None` for one
/// given in the frame of the feature that reads it.
fn plane_source(doc: &Document, plane: &PlaneRef) -> Option<FrameSource> {
    match plane {
        PlaneRef::Construction { feature, placement: None } => {
            doc.feature(feature.0).map(|f| FrameSource { feature: Some(feature.0), component: f.component })
        }
        PlaneRef::Datum { datum } => doc.stored_path_placement(&datum.path).map(|(component, _)| FrameSource { feature: None, component }),
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } | PlaneRef::AtAngle { base, .. } | PlaneRef::ThroughPoint { base, .. } => {
            plane_source(doc, base)
        }
        _ => None,
    }
}

/// Whether each tool, then each plane, of a Boundary Fill of `component` is another component's.
fn foreign_inputs(doc: &Document, st: &ModelState, component: u64, kind: &FeatureKind) -> Vec<bool> {
    let FeatureKind::BoundaryFill { planes, .. } = kind else { return Vec::new() };
    let tools = fill_tools(st, kind).into_iter().map(|t| st.body(&t).is_some_and(|b| doc.model_body_component(b) != component));
    tools.chain(planes.iter().map(|p| plane_source(doc, p).is_some_and(|s| s.component != component))).collect()
}

/// The frame to store for a fill of `component` that keeps its cells relative to `cells`, given in
/// the world, and reads `source`; `None` when the component's live placement says the same.
fn stored_frame(doc: &Document, component: u64, source: Option<FrameSource>, cells: &Mat) -> Option<Mat> {
    let ancestor = source.map_or(component, |s| doc.common_ancestor(component, s.component));
    let stored = crate::mat_mul(&crate::mat_inverse(&doc.component_transform(ancestor))?, cells);
    (crate::is_placement(&stored) && !(ancestor == component && crate::is_identity(&stored))).then_some(stored)
}

/// The captured frame of the Boundary Fill `f` once an edit gives it the inputs of `kind`: the fill
/// stays as far from its tools as its component went since it was made. The outer `None` when there
/// is nothing to keep, and the frame is captured as for a new fill. `st` is the model the fill
/// starts from.
pub fn fill_frame_after_edit(doc: &Document, st: &ModelState, f: &Feature, kind: &FeatureKind) -> Option<Option<Mat>> {
    f.profile_frame?;
    if !matches!((&f.kind, kind), (FeatureKind::BoundaryFill { .. }, FeatureKind::BoundaryFill { .. })) {
        return None;
    }
    let source = frame_source(doc, st, f.component, kind);
    (frame_source(doc, st, f.component, &f.kind).is_some() == source.is_some())
        .then(|| stored_frame(doc, f.component, source, &FillFrames::of(doc, st, f).cells))
}

/// The captured frame of the Boundary Fill `old` of `before` once features have moved between
/// components, as `new` of `after`, so the fill stays where it is in the world. The outer `None`
/// when no frame can do that.
///
/// A captured fill is carried away from the tools and planes of other components, while those of
/// its own component come along. So after the component has moved, all that it was carried from must
/// end up in other components, or every input in its own.
pub fn fill_frame_after_move(before: &Document, st: &ModelState, old: &Feature, after: &Document, new: &Feature) -> Option<Option<Mat>> {
    if old.profile_frame.is_none() {
        return Some(None);
    }
    let frames = FillFrames::of(before, st, old);
    let live = after.component_transform(new.component);
    let source = frame_source(after, st, new.component, &new.kind);
    let in_place = frames.cells.iter().flatten().zip(frames.live.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9);
    let mut cells = live;
    if !in_place {
        let was = foreign_inputs(before, st, old.component, &old.kind);
        let now = foreign_inputs(after, st, new.component, &new.kind);
        // With every input its own, the fill was carried from them all.
        let all = !was.contains(&true);
        let mut inputs = was.iter().map(|foreign| all || *foreign).zip(now);
        let carried = if source.is_some() {
            // The other components' inputs, all carried from or none; its own never.
            let carried = inputs.clone().find(|(_, foreign)| *foreign).is_some_and(|(carried, _)| carried);
            inputs.all(|(c, foreign)| c == (foreign && carried)).then_some(carried)?
        } else {
            let carried = inputs.clone().next().is_some_and(|(carried, _)| carried);
            inputs.all(|(c, _)| c == carried).then_some(carried)?
        };
        if carried {
            cells = crate::mat_mul(&crate::mat_mul(&frames.cells, &crate::mat_inverse(&frames.live)?), &live);
        }
    }
    Some(stored_frame(after, new.component, source, &cells))
}

/// Where a Boundary Fill reads its inputs and places its cells, in the world.
pub(crate) struct FillFrames {
    /// The frame the finished cells are kept relative to: where the fill's component stood when
    /// the fill was made, or its live placement when no frame was captured.
    pub cells: Mat,
    /// Where the tools and planes of the fill's own component are read. They keep the place they
    /// had beside the other component's geometry.
    pub own: Mat,
    /// The component's live placement.
    pub live: Mat,
}

impl FillFrames {
    pub fn of(doc: &Document, st: &ModelState, f: &Feature) -> Self {
        let live = doc.component_transform(f.component);
        let Some(captured) = f.profile_frame else { return Self { cells: live, own: live, live } };
        let source = frame_source(doc, st, f.component, &f.kind);
        let ancestor = source.map_or(f.component, |s| doc.common_ancestor(f.component, s.component));
        let cells = crate::mat_mul(&doc.component_transform(ancestor), &captured);
        // With every input in its own component (its tools were moved into it), the captured
        // frame is all that places the cells.
        Self { cells, own: if source.is_some() { cells } else { live }, live }
    }

    /// The frame a plane resolved for a feature of `component` is in.
    pub fn plane(&self, doc: &Document, component: u64, plane: &PlaneRef) -> Mat {
        if plane_source(doc, plane).is_some_and(|s| s.component != component) { self.live } else { self.own }
    }
}

/// Where a Combine of `st` keeps its target's body (`target_places`, #15374), as its components
/// stand in `doc`: in each component that holds the target's and that of a tool it uses up, and is
/// neither. A placed tool (#23542) needs none: its rules say where it goes against the target.
pub fn combine_target_places(doc: &Document, st: &ModelState, kind: &FeatureKind) -> Vec<PickedPlacement> {
    let FeatureKind::Combine { target, keep_tools: false, placement, .. } = kind else { return Vec::new() };
    let Some(body) = st.body(target).filter(|_| placement.is_empty()) else { return Vec::new() };
    let own = doc.model_body_component(body);
    let mut out: Vec<PickedPlacement> = Vec::new();
    for tool in combine_tools(st, kind).iter().filter_map(|tool| st.body(tool)) {
        // Where the tool stands inside the target's component, both go together anyway.
        let component = doc.common_ancestor(own, doc.model_body_component(tool));
        if component == own || out.iter().any(|p| p.component == component) {
            continue;
        }
        if let Some(placement) = body_place_in(doc, component, body) {
            out.push(PickedPlacement { component, placement });
        }
    }
    out
}

/// The Combine `old` edited into `new`, whose `target_places` are as for a new one: with the same
/// target it stays where it was against the tools it had, and in a design saved without places
/// those are met where they stand now.
pub fn keep_combine_target_places(st: &ModelState, old: &FeatureKind, new: &mut FeatureKind) {
    let FeatureKind::Combine { target: old_target, keep_tools: false, placement: old_rules, target_places: had, .. } = old else { return };
    let old_tools = combine_tools(st, old);
    let only_old_tools = combine_tools(st, new).iter().all(|t| old_tools.contains(t));
    let FeatureKind::Combine { target, keep_tools: false, placement, target_places, .. } = new else { return };
    if target != old_target || !placement.is_empty() || !old_rules.is_empty() {
        return;
    }
    if only_old_tools {
        target_places.clone_from(had);
        return;
    }
    target_places.retain(|p| !had.iter().any(|h| h.component == p.component));
    target_places.extend(had.iter().cloned());
}

/// The tools a Combine of `st` names, then those of the features it names.
fn combine_tools(st: &ModelState, kind: &FeatureKind) -> Vec<String> {
    let FeatureKind::Combine { tools, tool_features, .. } = kind else { return Vec::new() };
    let mut out: Vec<String> = tools.iter().map(|t| t.0.clone()).collect();
    for name in tool_features.iter().flat_map(|id| st.feature_body_names(id.0)) {
        if !out.iter().any(|o| o == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// Where `body` stands in `component`; `None` where that is no placement.
fn body_place_in(doc: &Document, component: u64, body: &ModelBody) -> Option<Mat> {
    let place = crate::mat_mul(&crate::mat_inverse(&doc.component_transform(component))?, &crate::eval::body_world(doc, body));
    crate::is_placement(&place).then_some(place)
}

/// The place a Combine keeps for its target's body to meet `tool` from, with the component it is
/// in: the nearest that holds the tool too, or any where the tool's component has left them all
/// since. `None` where it keeps none, the tool stands inside the target's component (they go
/// together), or the target stands there still.
fn kept_target<'p>(doc: &Document, places: &'p [PickedPlacement], target: &ModelBody, tool: &ModelBody) -> Option<&'p PickedPlacement> {
    if places.is_empty() {
        return None;
    }
    let above = doc.component_ancestors(doc.model_body_component(tool));
    if above.contains(&doc.model_body_component(target)) {
        return None;
    }
    let kept = above.iter().find_map(|c| places.iter().find(|p| p.component == *c)).or_else(|| places.first())?;
    if !crate::is_placement(&kept.placement) {
        return None;
    }
    let now = body_place_in(doc, kept.component, target)?;
    let there_still = now.iter().flatten().zip(kept.placement.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9);
    (!there_still).then_some(kept)
}

/// The move of a Combine's `tool` from its own frame into the one of its `target`: from where the
/// Combine keeps the target (`target_places`), else from where it stands. `None` when the two are
/// in one frame.
pub(crate) fn tool_into_target(doc: &Document, places: &[PickedPlacement], target: &ModelBody, tool: &ModelBody) -> Result<Option<Mat>> {
    let refused = || DocError::Invalid(format!("`{}` is placed where it cannot be combined", target.name));
    if let Some(kept) = kept_target(doc, places, target, tool) {
        let tool_there = body_place_in(doc, kept.component, tool).ok_or_else(refused)?;
        return Ok(Some(crate::mat_mul(&crate::mat_inverse(&kept.placement).ok_or_else(refused)?, &tool_there)));
    }
    let (target_world, world) = (crate::eval::body_world(doc, target), crate::eval::body_world(doc, tool));
    if target_world == world {
        return Ok(None);
    }
    Ok(Some(crate::mat_mul(&crate::mat_inverse(&target_world).ok_or_else(refused)?, &world)))
}
