//! What a feature with a captured frame ([`crate::Feature::profile_frame`]) reads from another
//! component: the sketch of a constructor, or the bodies and planes of a Boundary Fill.

use crate::{Document, Feature, FeatureKind, Mat, ModelState, PlaneRef};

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
    let FeatureKind::BoundaryFill { tools, planes, .. } = kind else { return None };
    let bodies = tools.iter().filter_map(|t| st.body(t)).map(|b| FrameSource { feature: Some(b.feature), component: doc.model_body_component(b) });
    bodies.chain(planes.iter().filter_map(|p| plane_source(doc, p))).find(|source| source.component != component)
}

/// The component a plane is kept in, for a plane found again in its owner's frame. `None` for one
/// given in the frame of the feature that reads it.
fn plane_source(doc: &Document, plane: &PlaneRef) -> Option<FrameSource> {
    match plane {
        PlaneRef::Construction { feature, placement: None } => {
            doc.feature(feature.0).map(|f| FrameSource { feature: Some(feature.0), component: f.component })
        }
        PlaneRef::Datum { datum } => doc.stored_path_placement(&datum.path).map(|(component, _)| FrameSource { feature: None, component }),
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => plane_source(doc, base),
        _ => None,
    }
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
