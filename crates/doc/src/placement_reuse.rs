//! Retain a proven evaluation across changes to assembly placement. Unknown feature kinds
//! use the ordinary evaluator; adding an eligible kind requires checking all of its inputs.

use super::{Document, Feature, FeatureKind, Model, ModelState, Operation, PlaneRef};
use std::sync::{Arc, Weak};

#[derive(Clone, Debug)]
pub(super) struct Inputs {
    document: Arc<Document>,
    state: Weak<ModelState>,
}

impl Model {
    /// Evaluate a shared document, retaining a proof for subsequent placement-only changes.
    /// Returns whether the timeline was evaluated. The normal `evaluate` remains available
    /// for callers without a shared document and invalidates this proof.
    ///
    /// Only explicitly supported local geometry qualifies. Geometry edits, unknown feature
    /// kinds, stale/primed results and `no_cache` continue through the ordinary evaluator.
    pub fn evaluate_shared(&mut self, doc: &Arc<Document>) -> bool {
        if self.is_shown_only() {
            return false;
        }
        let reusable = !self.no_cache
            && self.primed.is_empty()
            && !doc.has_capture_position_timeline()
            && !self.has_pending_import_checks()
            && self.placement_inputs.as_ref().is_some_and(|inputs| {
                inputs.state.upgrade().is_some_and(|state| Arc::ptr_eq(&state, &self.state()))
                    && !self.is_stale()
                    && (Arc::ptr_eq(doc, &inputs.document) || same_geometry_inputs(doc, &inputs.document))
            });
        // Or the checks of the last evaluation still run ([`Model::set_background_checks`]) and
        // `doc` is what it evaluated: evaluating again would keep every result, after waiting
        // for the checks.
        if reusable || (!self.no_cache && self.checking_features() && self.is_current(doc)) {
            self.last_recomputed = 0;
            self.last_restored = 0;
            return false;
        }
        self.evaluate(doc);
        self.mark_fingerprinted(doc);
        if !self.no_cache && self.primed.is_empty() && self.placement_local {
            self.placement_inputs = Some(Inputs { document: doc.clone(), state: Arc::downgrade(&self.state()) });
        }
        true
    }

    /// [`Model::refingerprint`] for a shared document: a proof that held for the results before
    /// is kept for `doc`, since nothing was built differently (pinned body names, say). The
    /// first `keep` results keep their fingerprints: [`Model::pinned_prefix`] of the document
    /// before the pins, or 0.
    pub fn refingerprint_shared(&mut self, doc: &Arc<Document>, keep: usize) {
        let proven = !self.no_cache
            && self.primed.is_empty()
            && self.placement_inputs.as_ref().is_some_and(|inputs| inputs.state.upgrade().is_some_and(|state| Arc::ptr_eq(&state, &self.state())))
            && !self.is_stale();
        self.refingerprint_from(doc, keep);
        self.mark_fingerprinted(doc);
        if proven && self.placement_local {
            self.placement_inputs = Some(Inputs { document: doc.clone(), state: Arc::downgrade(&self.state()) });
        }
    }
}

pub(super) fn local_plane(plane: &PlaneRef, depth: usize) -> bool {
    if depth > crate::MAX_PLACEMENT_DEPTH {
        return false;
    }
    match plane {
        PlaneRef::Origin { name: _ } | PlaneRef::Custom { plane: _ } | PlaneRef::Placed { origin: _, x_dir: _, y_dir: _ } => true,
        PlaneRef::Offset { base, distance: _ }
        | PlaneRef::Flipped { base, about_y: _ }
        | PlaneRef::AtAngle { base, axis_origin: _, axis_dir: _, angle: _, line: None, pivot: None, .. } => local_plane(base, depth + 1),
        _ => false,
    }
}

/// Whether no feature after the mirror `f` can cut, join or otherwise build on bodies: only
/// features that read none, and further mirrors, which copy them. A boolean depends on how a
/// copy's revolved faces are turned, so a copy it may reach is made with
/// [`solidcraft_kernel::transform_matrix`]; one that is only shown needs no search for that. It
/// depends on the design alone, so a design evaluates the same however it was reached.
pub(super) fn copies_only_shown(doc: &Document, f: &Feature) -> bool {
    let mut later = doc.features.iter().skip_while(|g| g.id != f.id).skip(1);
    let mut components = std::collections::HashMap::with_capacity(doc.features.len());
    for g in &doc.features {
        components.entry(g.id).or_insert(g.component);
    }
    let copies = |g: &Feature| matches!(&g.kind, FeatureKind::Mirror { features, combine: false, .. } if features.is_empty());
    later.all(|g| copies(g) || local_geometry(g, &components))
}

pub(super) fn local_geometry(f: &Feature, components: &std::collections::HashMap<u64, u64>) -> bool {
    // Persistent picked-face/edge attachments can move an otherwise literal input.
    if !f.face_names.is_empty() || !f.edge_names.is_empty() || !f.edge_refs.is_empty() {
        return false;
    }
    match &f.kind {
        // A cylinder placed by reference edges follows the body it stands on.
        FeatureKind::Cylinder { references, .. } if !references.is_empty() => false,
        FeatureKind::Box { corner: _, length: _, width: _, height: _, operation: Operation::NewBody, centred: _ }
        | FeatureKind::Cylinder { base: _, axis: _, radius: _, height: _, operation: Operation::NewBody, references: _ }
        | FeatureKind::Sphere { center: _, radius: _, operation: Operation::NewBody }
        | FeatureKind::Torus { center: _, major: _, minor: _, operation: Operation::NewBody }
        | FeatureKind::Import { file: _, step: _, components: _, skip: _, records: _, body_index: _ }
        | FeatureKind::MeshImport { file: _, meshes: _ } => true,
        FeatureKind::Sketch { plane, sketch } => sketch.links.is_empty() && sketch.wires.is_empty() && local_plane(plane, 0),
        FeatureKind::Extrude { sketch, profiles: _, extent, operation: Operation::NewBody, targets: _, thin: _ } => {
            let crate::Extent {
                distance: _,
                convention: _,
                direction: _,
                distance2: _,
                start_offset: _,
                symmetric_offset: _,
                through_all,
                second_follows_first: _,
                through_all_to_corner: _,
                taper: _,
                taper2: _,
                to,
                to_offset: _,
                through_all2,
                to2,
                to_offset2: _,
                from,
                corner: _,
                to_body_apart: _,
                from_level: _,
                picked_placements: _,
                one_sided_direction: _,
                to_ref: _,
                from_ref: _,
                extend_to_face: _,
            } = extent;
            to.is_none() && from.is_none() && !through_all && !through_all2 && to2.is_none() && components.get(&sketch.0) == Some(&f.component)
        }
        _ => false,
    }
}

/// Every non-placement field is named, so a new input requires an explicit decision here.
/// Assembly records do not feed any of the feature kinds accepted by `local_geometry`.
fn same_geometry_inputs(a: &Document, b: &Document) -> bool {
    let Document {
        newer_file: _,
        render,
        format,
        format_pending,
        name,
        units,
        metadata,
        params,
        features,
        marker,
        next_id,
        reserved_body_names,
        components,
        occurrences: _,
        assembly: _,
        // Drawings draw the model; they feed none of it.
        drawings: _,
        sheet,
        plastic,
        parts,
        links,
        // What a file keeps of its links; a design in memory holds their bodies either way.
        linked_bodies_left_out: _,
        configs,
        favorites,
        canvases,
        param_comments,
        text_params,
        next_component_color_index: _,
        materials,
        print_faces,
        // Read only by robot exports: no feature's geometry depends on it.
        collision_shapes: _,
        // Display only: no feature's geometry depends on it.
        edgeless_bodies: _,
        user_materials,
        appearances,
        body_components,
        body_offsets,
        browser_groups,
        timeline_groups,
        browser_order,
        named_views,
        home_view,
        saved_sections,
        visibility,
        point_clouds,
        // Display only: a plane's drawn size shapes nothing.
        plane_extents: _,
        // Display only: the design's own view frame shapes nothing.
        view_frame: _,
        notes: _,
        // Plugin data is kept beside the design; no feature reads it.
        plugin_data: _,
        // Weld graphics do not feed feature evaluation.
        welds: _,
    } = a;
    (Arc::ptr_eq(render, &b.render) || *render == b.render)
        && *format == b.format
        && *format_pending == b.format_pending
        && *name == b.name
        && *units == b.units
        && *metadata == b.metadata
        && *params == b.params
        && features.len() == b.features.len()
        && features.iter().zip(&b.features).all(|(a, b)| same_feature(a, b))
        && *marker == b.marker
        && *next_id == b.next_id
        && *reserved_body_names == b.reserved_body_names
        && components.len() == b.components.len()
        && components.iter().zip(&b.components).all(|(a, b)| same_eval_component(a, b))
        && *sheet == b.sheet
        && *plastic == b.plastic
        && *parts == b.parts
        && *links == b.links
        && *configs == b.configs
        && *favorites == b.favorites
        && *canvases == b.canvases
        && *param_comments == b.param_comments
        && *text_params == b.text_params
        && *materials == b.materials
        && *print_faces == b.print_faces
        && *user_materials == b.user_materials
        && *appearances == b.appearances
        && *body_components == b.body_components
        && *body_offsets == b.body_offsets
        && *browser_groups == b.browser_groups
        && *timeline_groups == b.timeline_groups
        && *browser_order == b.browser_order
        && *named_views == b.named_views
        && *home_view == b.home_view
        && *saved_sections == b.saved_sections
        && *visibility == b.visibility
        && *point_clouds == b.point_clouds
}

/// Compare component fields that geometry evaluation can read; display and metadata fields
/// (`history_hidden`, `identification_color`, `metadata`, etc.) never affect geometry (#22662).
fn same_eval_component(a: &crate::Component, b: &crate::Component) -> bool {
    let crate::Component {
        id,
        name,
        parent,
        identification_color: _,
        identification_color_index: _,
        metadata: _,
        properties: _,
        name_split: _,
        history_hidden: _,
        physical_override: _,
    } = a;
    *id == b.id && *name == b.name && *parent == b.parent
}

/// Compare feature definitions without traversing immutable imported payloads. A replacement
/// allocation conservatively evaluates again, even when it happens to contain equal bytes.
fn same_feature(a: &Feature, b: &Feature) -> bool {
    let Feature {
        id,
        name,
        suppressed,
        body_names,
        requested_body_names: _, // Naming provenance never changes evaluated geometry.
        param_names,
        component,
        edge_refs,
        edge_names,
        face_names,
        plain_face_names,
        participants,
        touching,
        shell_piece_order,
        kernel_piece_order,
        least_face_piece_order,
        pattern_names_in_order,
        inserted,
        link_faces,
        link_threads,
        profile_frame,
        kind,
    } = a;
    *id == b.id
        && *name == b.name
        && *suppressed == b.suppressed
        && *body_names == b.body_names
        && *param_names == b.param_names
        && *component == b.component
        && *edge_refs == b.edge_refs
        && *edge_names == b.edge_names
        && *face_names == b.face_names
        && *plain_face_names == b.plain_face_names
        && *participants == b.participants
        && *touching == b.touching
        && *profile_frame == b.profile_frame
        && *shell_piece_order == b.shell_piece_order
        && *kernel_piece_order == b.kernel_piece_order
        && *least_face_piece_order == b.least_face_piece_order
        && *pattern_names_in_order == b.pattern_names_in_order
        && *inserted == b.inserted
        && *link_faces == b.link_faces
        && *link_threads == b.link_threads
        && match (kind, &b.kind) {
            (FeatureKind::MeshImport { file: a, meshes }, FeatureKind::MeshImport { file: b, meshes: other }) => {
                a == b
                    && meshes.len() == other.len()
                    && meshes.iter().zip(other).all(|(a, b)| {
                        let crate::MeshData { name, positions, triangles, corner_normals, color } = a;
                        *name == b.name
                            && *color == b.color
                            && Arc::ptr_eq(positions, &b.positions)
                            && Arc::ptr_eq(triangles, &b.triangles)
                            && Arc::ptr_eq(corner_normals, &b.corner_normals)
                    })
            }
            (
                FeatureKind::Import { file: a, step, components, skip, records, body_index },
                FeatureKind::Import {
                    file: b,
                    step: other,
                    components: other_components,
                    skip: other_skip,
                    records: other_records,
                    body_index: other_index,
                },
            ) => {
                let same_records = match (records, other_records) {
                    (Some(r), Some(o)) => Arc::ptr_eq(r, o),
                    (None, None) => true,
                    _ => false,
                };
                a == b
                    && Arc::ptr_eq(step, other)
                    && components == other_components
                    && skip == other_skip
                    && body_index == other_index
                    && same_records
            }
            (a, b) => a == b,
        }
}
