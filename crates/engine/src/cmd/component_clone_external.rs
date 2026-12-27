//! Planning and frame/scope adaptation for external features touching a copied component.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use solidcraft_doc::{BodyName, Document, Feature, FeatureId, FeatureKind, Mat, ModelBody, Operation, ScaleAbout};

use super::{ExternalBodyChange, Source};

pub(super) struct BroughtExternal {
    pub(super) target_comp: u64,
    pub(super) affected_bodies: Vec<String>,
    pub(super) frame_delta: Option<Mat>,
    pub(super) is_dependency: bool,
}

pub(super) struct ExternalPlan {
    pub(super) plan_feats: Vec<Feature>,
    pub(super) brought: BTreeMap<u64, BroughtExternal>,
    pub(super) interval_changes: Vec<BTreeMap<String, ExternalBodyChange>>,
    pub(super) first_external_creation_slot: BTreeMap<String, usize>,
    pub(super) fold_notices: Vec<String>,
}

enum KindFrameMode {
    BodyFrame,
    BodyFrameSingle,
    Combine,
    ComponentFrame,
    MixedIdentityOnly,
}

struct Tier1Classification {
    target_comp: u64,
    affected_bodies: Vec<String>,
    frame_delta: Option<Mat>,
    deps: Vec<(u64, Mat)>,
}

fn classify_kind_mode(kind: &FeatureKind) -> Option<KindFrameMode> {
    match kind {
        FeatureKind::Hole { points: None, position_in_component: false, to: None, to_ref: None, .. }
        | FeatureKind::Move { copy: false, rotate_about: None, .. }
        | FeatureKind::Remove { .. }
        | FeatureKind::Scale { about: None | Some(ScaleAbout::Centre), .. } => Some(KindFrameMode::BodyFrame),

        FeatureKind::Fillet { .. }
        | FeatureKind::Chamfer { .. }
        | FeatureKind::VertexChamfer { .. }
        | FeatureKind::Shell { .. }
        | FeatureKind::OffsetFace { .. }
        | FeatureKind::DeleteFace { .. }
        | FeatureKind::Dome { .. }
        | FeatureKind::Dogbone { .. }
        | FeatureKind::TransformFace { .. }
        | FeatureKind::Boss { .. }
        | FeatureKind::Lip { .. }
        | FeatureKind::SnapFit { .. }
        | FeatureKind::Rest { .. }
        | FeatureKind::Thread { up_to: None, .. } => Some(KindFrameMode::BodyFrameSingle),

        FeatureKind::Combine { .. } => Some(KindFrameMode::Combine),

        FeatureKind::Hole { points: None, position_in_component: true, to: None, to_ref: None, .. }
        | FeatureKind::Hole { points: Some(_), to: None, to_ref: None, .. } => Some(KindFrameMode::ComponentFrame),

        FeatureKind::Box { operation, .. }
        | FeatureKind::Cylinder { operation, .. }
        | FeatureKind::Sphere { operation, .. }
        | FeatureKind::Torus { operation, .. }
        | FeatureKind::Cone { operation, .. }
        | FeatureKind::Wedge { operation, .. }
        | FeatureKind::Extrude { operation, .. }
        | FeatureKind::Revolve { operation, .. }
        | FeatureKind::Sweep { operation, .. }
        | FeatureKind::Loft { operation, .. }
        | FeatureKind::Pipe { operation, .. }
        | FeatureKind::SolidSweep { operation, .. }
        | FeatureKind::Coil { operation, .. }
            if *operation != Operation::NewBody =>
        {
            Some(KindFrameMode::ComponentFrame)
        }

        FeatureKind::Draft { .. }
        | FeatureKind::SplitFace { .. }
        | FeatureKind::ReplaceFace { .. }
        | FeatureKind::Split { .. }
        | FeatureKind::Move { copy: false, rotate_about: Some(_), .. }
        | FeatureKind::Scale { about: Some(ScaleAbout::Pick { .. }), .. }
        | FeatureKind::Hole { to: Some(_), to_ref: None, .. }
        | FeatureKind::Thread { up_to: Some(_), .. } => Some(KindFrameMode::MixedIdentityOnly),

        _ => None,
    }
}

/// The body a feature that edits one body at its picks names.
pub(super) fn feature_body_field(kind: &FeatureKind) -> Option<&BodyName> {
    match kind {
        FeatureKind::Fillet { body, .. }
        | FeatureKind::Chamfer { body, .. }
        | FeatureKind::VertexChamfer { body, .. }
        | FeatureKind::Shell { body, .. }
        | FeatureKind::OffsetFace { body, .. }
        | FeatureKind::DeleteFace { body, .. }
        | FeatureKind::Dome { body, .. }
        | FeatureKind::Dogbone { body, .. }
        | FeatureKind::Draft { body, .. }
        | FeatureKind::ReplaceFace { body, .. }
        | FeatureKind::Boss { body, .. }
        | FeatureKind::Lip { body, .. }
        | FeatureKind::SnapFit { body, .. }
        | FeatureKind::Rest { body, .. } => body.as_ref(),
        FeatureKind::SplitFace { body, face_bodies, .. } if face_bodies.is_empty() => body.as_ref(),
        FeatureKind::TransformFace { body, .. } | FeatureKind::Split { body, .. } => Some(body),
        _ => None,
    }
}

fn feature_has_disallowed_external_names(
    f: &Feature,
    target_comp: u64,
    affected_bodies: &[String],
    selected: &BTreeSet<u64>,
    before_by_name: &HashMap<&str, &ModelBody>,
    source_body_comp: &dyn Fn(&ModelBody) -> u64,
) -> bool {
    let mut scoped_kind = f.kind.clone();
    prepare_brought_kind(
        &mut scoped_kind,
        &BroughtExternal { target_comp, affected_bodies: affected_bodies.to_vec(), frame_delta: None, is_dependency: false },
        None,
    );
    for body in scoped_kind.input_bodies().into_iter().chain(solidcraft_doc::feature_face_anchor_bodies(f)) {
        let in_selected = before_by_name.get(body.as_str()).copied().is_some_and(|b| selected.contains(&source_body_comp(b)));
        if !in_selected {
            return true;
        }
    }
    false
}

fn collect_feature_exprs<'a>(f: &'a Feature, out: &mut Vec<&'a str>) {
    out.extend(f.kind.expressions());
    if let FeatureKind::Sketch { sketch, .. } = &f.kind {
        for (_, expr) in sketch.wire_point_exprs() {
            out.push(expr.as_str());
        }
    }
}

fn collect_direct_dep_ids(f: &Feature) -> Vec<u64> {
    let mut ids = f.kind.referenced_features();
    if let FeatureKind::Sketch { sketch, .. } = &f.kind {
        for link in &sketch.links {
            for pin in &link.sketch_placements {
                ids.push(pin.sketch);
            }
        }
    }
    ids
}

fn is_pure_helper(f: &Feature) -> bool {
    matches!(
        f.kind,
        FeatureKind::Sketch { .. }
            | FeatureKind::ConstructionPlane { .. }
            | FeatureKind::ConstructionAxis { .. }
            | FeatureKind::ConstructionPoint { .. }
    )
}

fn dep_references_external_body(
    dep: &Feature,
    selected: &BTreeSet<u64>,
    owned_features: &BTreeSet<u64>,
    dep_before_by_name: &HashMap<&str, &ModelBody>,
    before_by_name: &HashMap<&str, &ModelBody>,
    source_body_comp: &dyn Fn(&ModelBody) -> u64,
) -> bool {
    let body_ok = |name: &str| {
        dep_before_by_name
            .get(name)
            .or_else(|| before_by_name.get(name))
            .copied()
            .is_some_and(|b| selected.contains(&source_body_comp(b)) || owned_features.contains(&b.feature))
    };
    for b in dep.kind.input_bodies() {
        if !body_ok(&b) {
            return true;
        }
    }
    for b in solidcraft_doc::feature_face_anchor_bodies(dep) {
        if !body_ok(&b) {
            return true;
        }
    }
    if let FeatureKind::Sketch { sketch, .. } = &dep.kind {
        for link in &sketch.links {
            for b in link.source.bodies() {
                if !body_ok(b) {
                    return true;
                }
            }
        }
        for constraint in &sketch.wire_constraints {
            if let Some(solidcraft_sketch::PlaneOf::Model(plane)) = constraint.kind.plane() {
                for b in plane.source.bodies() {
                    if !body_ok(b) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn compute_frame_delta(source: &Document, from_comp: u64, to_comp: u64) -> Option<Mat> {
    if from_comp == to_comp {
        return Some(solidcraft_doc::IDENTITY);
    }
    let src_frame = source.component_transform(from_comp);
    let dst_frame = source.component_transform(to_comp);
    let inv_dst = solidcraft_doc::mat_inverse(&dst_frame)?;
    let delta = solidcraft_doc::mat_mul(&inv_dst, &src_frame);
    if !solidcraft_doc::is_identity(&delta) {
        let occ_count = |c: u64| source.occurrences.iter().filter(|o| o.component == c).count();
        if (from_comp != 0 && occ_count(from_comp) > 1) || (to_comp != 0 && occ_count(to_comp) > 1) {
            return None;
        }
    }
    Some(delta)
}

#[allow(clippy::too_many_arguments)]
fn try_bring_external_feature(
    f: &Feature,
    source: &Document,
    origin: &Source<'_>,
    component: u64,
    selected: &BTreeSet<u64>,
    owned_features: &BTreeSet<u64>,
    brought: &BTreeMap<u64, BroughtExternal>,
    generated_parameters: &BTreeSet<&str>,
    before_by_name: &HashMap<&str, &ModelBody>,
    source_body_comp: &dyn Fn(&ModelBody) -> u64,
    modified: &[(String, u64)],
    removed: &[(String, u64)],
) -> Option<Tier1Classification> {
    let mode = classify_kind_mode(&f.kind)?;
    let mut affected_set: BTreeSet<String> = BTreeSet::new();
    let mut comp_set: BTreeSet<u64> = BTreeSet::new();
    for (name, comp) in modified.iter().chain(removed) {
        affected_set.insert(name.clone());
        comp_set.insert(*comp);
    }
    let affected_bodies: Vec<String> = affected_set.into_iter().collect();
    if affected_bodies.is_empty() {
        return None;
    }
    // Bodies of several parts scaled as one are scaled about one point: a copy of one of the parts
    // has not all of them, and can be without the one that point is given in.
    if let FeatureKind::Scale { bodies, .. } = &f.kind
        && f.kind.scales_as_placed()
        && (comp_set.len() != 1 || bodies.iter().any(|b| !affected_bodies.contains(&b.0)))
    {
        return None;
    }

    let (target_comp, needs_delta, require_identity) = match mode {
        KindFrameMode::BodyFrame => {
            let target = if comp_set.len() == 1 { comp_set.iter().next().copied().unwrap_or(component) } else { component };
            (target, false, false)
        }
        KindFrameMode::BodyFrameSingle => {
            if affected_bodies.len() != 1 || comp_set.len() != 1 {
                return None;
            }
            (comp_set.iter().next().copied()?, false, false)
        }
        KindFrameMode::Combine => {
            if comp_set.len() != 1 {
                return None;
            }
            let FeatureKind::Combine { target, tools, .. } = &f.kind else {
                return None;
            };
            let target_ok = before_by_name.get(target.as_ref()).copied().is_some_and(|b| selected.contains(&source_body_comp(b)));
            let tools_ok =
                tools.iter().all(|tool| before_by_name.get(tool.as_ref()).copied().is_some_and(|b| selected.contains(&source_body_comp(b))));
            if !target_ok || !tools_ok {
                return None;
            }
            (comp_set.iter().next().copied()?, false, false)
        }
        KindFrameMode::ComponentFrame => {
            if comp_set.len() != 1 {
                return None;
            }
            (comp_set.iter().next().copied()?, true, false)
        }
        KindFrameMode::MixedIdentityOnly => {
            if comp_set.len() != 1 {
                return None;
            }
            (comp_set.iter().next().copied()?, true, true)
        }
    };

    if let Some(body) = feature_body_field(&f.kind)
        && !affected_bodies.iter().any(|name| name == body.as_ref())
    {
        return None;
    }
    if feature_has_disallowed_external_names(f, target_comp, &affected_bodies, selected, before_by_name, source_body_comp) {
        return None;
    }

    let from_comp = match &f.kind {
        FeatureKind::Hole { points: Some(sp), .. } => source.feature(sp.sketch.0).map_or(f.component, |s| s.component),
        _ => f.component,
    };
    let frame_delta = if needs_delta {
        let delta = compute_frame_delta(source, from_comp, target_comp)?;
        if require_identity && !solidcraft_doc::is_identity(&delta) {
            return None;
        }
        Some(delta)
    } else {
        None
    };

    // Refuse if feature references an external feature by name (e.g. frame members).
    for name in f.kind.referenced_feature_names() {
        let known = source.features.iter().find(|feat| feat.name == name).is_some_and(|feat| selected.contains(&feat.component));
        if !known {
            return None;
        }
    }

    // Collect transitive pure external dependencies.
    let mut deps: Vec<(u64, Mat)> = Vec::new();
    let mut seen_deps: BTreeSet<u64> = BTreeSet::new();
    let mut stack: Vec<(u64, usize)> = collect_direct_dep_ids(f).into_iter().map(|id| (id, 0)).collect();
    let mut dep_features: Vec<&Feature> = Vec::new();
    while let Some((dep_id, depth)) = stack.pop() {
        if depth >= 16 {
            return None;
        }
        if owned_features.contains(&dep_id) || brought.contains_key(&dep_id) || !seen_deps.insert(dep_id) {
            continue;
        }
        let dep = source.feature(dep_id)?;
        if dep.suppressed || origin.model.feature_has_error(dep_id) || !is_pure_helper(dep) {
            return None;
        }
        let dep_before = origin.model.state_before(dep.id);
        let dep_before_by_name = dep_before.bodies_by_name();
        if dep_references_external_body(dep, selected, owned_features, &dep_before_by_name, before_by_name, source_body_comp) {
            return None;
        }
        if !dep.kind.referenced_feature_names().is_empty() {
            return None;
        }
        let dep_delta = compute_frame_delta(source, dep.component, target_comp)?;
        if (origin.other_design || !solidcraft_doc::is_identity(&dep_delta))
            && let FeatureKind::Sketch { sketch, .. } = &dep.kind
            && sketch.links.iter().any(|link| link.placement.is_some())
        {
            return None;
        }
        deps.push((dep_id, dep_delta));
        dep_features.push(dep);
        for next_id in collect_direct_dep_ids(dep) {
            stack.push((next_id, depth + 1));
        }
    }

    // Verify all referenced generated model parameters belong to copied/brought features.
    let mut allowed_model_params: BTreeSet<&str> = BTreeSet::new();
    for feat in source.features.iter().filter(|feat| owned_features.contains(&feat.id) || brought.contains_key(&feat.id)) {
        for p in &feat.param_names {
            allowed_model_params.insert(p.as_str());
        }
        if let FeatureKind::Sketch { sketch, .. } = &feat.kind {
            for p in sketch.dimension_params().into_iter().chain(sketch.driven_dimension_params()) {
                allowed_model_params.insert(p.as_str());
            }
        }
    }
    for feat in std::iter::once(f).chain(dep_features.iter().copied()) {
        for p in &feat.param_names {
            allowed_model_params.insert(p.as_str());
        }
        if let FeatureKind::Sketch { sketch, .. } = &feat.kind {
            for p in sketch.dimension_params().into_iter().chain(sketch.driven_dimension_params()) {
                allowed_model_params.insert(p.as_str());
            }
        }
    }
    let mut exprs: Vec<&str> = Vec::new();
    collect_feature_exprs(f, &mut exprs);
    for dep in &dep_features {
        collect_feature_exprs(dep, &mut exprs);
    }
    for expr in exprs {
        for r in solidcraft_doc::expr::references(expr) {
            if generated_parameters.contains(r.as_str()) && !allowed_model_params.contains(r.as_str()) {
                return None;
            }
        }
    }

    Some(Tier1Classification { target_comp, affected_bodies, frame_delta, deps })
}

fn feature_read_bodies(f: &Feature) -> BTreeSet<String> {
    let mut bodies: BTreeSet<String> = f.kind.input_bodies().into_iter().collect();
    bodies.extend(solidcraft_doc::feature_face_anchor_bodies(f));
    bodies.extend(f.participants.iter().cloned());
    if let FeatureKind::Sketch { sketch, .. } = &f.kind {
        for link in &sketch.links {
            for b in link.source.bodies() {
                bodies.insert(b.to_string());
            }
        }
        for constraint in &sketch.wire_constraints {
            if let Some(solidcraft_sketch::PlaneOf::Model(plane)) = constraint.kind.plane() {
                for b in plane.source.bodies() {
                    bodies.insert(b.to_string());
                }
            }
        }
    }
    bodies
}

fn feature_touched_bodies(
    f: &Feature,
    origin: &Source<'_>,
    selected: &BTreeSet<u64>,
    brought: &BTreeMap<u64, BroughtExternal>,
    source_body_comp: &dyn Fn(&ModelBody) -> u64,
) -> BTreeSet<String> {
    let mut touched = BTreeSet::new();
    if let Some(info) = brought.get(&f.id) {
        touched.extend(info.affected_bodies.iter().cloned());
        return touched;
    }
    if let Some(created) = origin.model.all_created_body_names(f.id) {
        touched.extend(created);
    }
    if let Some(edited) = origin.model.edited_body(f.id) {
        touched.insert(edited);
    }
    let before = origin.model.state_before(f.id);
    if let Some(after) = origin.model.result_state(f.id)
        && !Arc::ptr_eq(&before, &after)
    {
        let before_by_name = before.bodies_by_name();
        let after_by_name = after.bodies_by_name();
        for b_after in &after.bodies {
            let comp = source_body_comp(b_after);
            if selected.contains(&comp) && before_by_name.get(b_after.name.as_str()).copied().is_none_or(|prev| !prev.body.same(&b_after.body)) {
                touched.insert(b_after.name.clone());
            }
        }
        for b_before in &before.bodies {
            if selected.contains(&source_body_comp(b_before)) && !after_by_name.contains_key(b_before.name.as_str()) {
                touched.insert(b_before.name.clone());
            }
        }
    }
    if let FeatureKind::BodyTransfer { bodies, .. } = &f.kind {
        for b in bodies {
            touched.insert(b.as_ref().to_string());
        }
    }
    touched.extend(f.kind.input_bodies());
    touched.extend(f.participants.iter().cloned());
    touched
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan_external_features(
    source: &Document,
    origin: &Source<'_>,
    component: u64,
    selected: &BTreeSet<u64>,
    owned_features: &BTreeSet<u64>,
    generated_parameters: &BTreeSet<&str>,
    demoted_external: &BTreeSet<u64>,
) -> ExternalPlan {
    let source_feature_components: HashMap<u64, u64> = source.features.iter().map(|f| (f.id, f.component)).collect();
    let source_body_comp = |b: &ModelBody| source.model_body_component_with(b, |id| source_feature_components.get(&id).copied());
    let mut brought: BTreeMap<u64, BroughtExternal> = BTreeMap::new();
    let mut raw_tier2: Vec<(usize, String, ExternalBodyChange)> = Vec::new();
    let mut first_external_creation_src_idx: BTreeMap<String, usize> = BTreeMap::new();

    for (src_idx, f) in source.features.iter().enumerate() {
        if owned_features.contains(&f.id) || !origin.model.result_is_active(f.id) {
            continue;
        }
        let before = origin.model.state_before(f.id);
        let Some(after) = origin.model.result_state(f.id) else {
            continue;
        };
        if Arc::ptr_eq(&before, &after) {
            continue;
        }
        let before_by_name = before.bodies_by_name();
        let after_by_name = after.bodies_by_name();

        let mut modified: Vec<(String, u64)> = Vec::new();
        let mut entered: Vec<(String, u64, ModelBody)> = Vec::new();
        let mut removed: Vec<(String, u64)> = Vec::new();
        let mut departed: Vec<(String, u64)> = Vec::new();

        for b_after in &after.bodies {
            let comp = source_body_comp(b_after);
            if !selected.contains(&comp) {
                continue;
            }
            let b_before = before_by_name.get(b_after.name.as_str()).copied();
            if b_before.is_none() {
                first_external_creation_src_idx.entry(b_after.name.clone()).or_insert(src_idx);
            }
            if let Some(prev) = b_before
                && source_body_comp(prev) == comp
            {
                if !prev.body.same(&b_after.body) {
                    modified.push((b_after.name.clone(), comp));
                }
            } else {
                entered.push((b_after.name.clone(), comp, b_after.clone()));
            }
        }
        for b_before in &before.bodies {
            let comp = source_body_comp(b_before);
            if !selected.contains(&comp) {
                continue;
            }
            match after_by_name.get(b_before.name.as_str()).copied() {
                None => removed.push((b_before.name.clone(), comp)),
                Some(b_after) if !selected.contains(&source_body_comp(b_after)) => departed.push((b_before.name.clone(), comp)),
                Some(_) => {}
            }
        }

        if modified.is_empty() && entered.is_empty() && removed.is_empty() && departed.is_empty() {
            continue;
        }

        let tier1 = if !demoted_external.contains(&f.id) && entered.is_empty() && departed.is_empty() && !(modified.is_empty() && removed.is_empty())
        {
            try_bring_external_feature(
                f,
                source,
                origin,
                component,
                selected,
                owned_features,
                &brought,
                generated_parameters,
                &before_by_name,
                &source_body_comp,
                &modified,
                &removed,
            )
        } else {
            None
        };

        if let Some(classified) = tier1 {
            for (dep_id, dep_delta) in classified.deps {
                brought.insert(
                    dep_id,
                    BroughtExternal {
                        target_comp: classified.target_comp,
                        affected_bodies: Vec::new(),
                        frame_delta: Some(dep_delta),
                        is_dependency: true,
                    },
                );
            }
            brought.insert(
                f.id,
                BroughtExternal {
                    target_comp: classified.target_comp,
                    affected_bodies: classified.affected_bodies,
                    frame_delta: classified.frame_delta,
                    is_dependency: false,
                },
            );
        } else {
            for (name, _) in modified {
                if let Some(body) = after_by_name.get(name.as_str()).copied() {
                    raw_tier2.push((src_idx, name, ExternalBodyChange::Freeze { body: Box::new(body.clone()), src_idx, feat_name: f.name.clone() }));
                }
            }
            for (name, _, body) in entered {
                raw_tier2.push((src_idx, name, ExternalBodyChange::Freeze { body: Box::new(body), src_idx, feat_name: f.name.clone() }));
            }
            for (name, comp) in removed.into_iter().chain(departed) {
                raw_tier2.push((src_idx, name, ExternalBodyChange::Remove(comp)));
            }
        }
    }

    let candidate_feats: Vec<Feature> =
        source.features.iter().filter(|f| owned_features.contains(&f.id) || brought.contains_key(&f.id)).cloned().collect();

    // Compute latest Tier-2 Freeze cut per body.
    let mut fold_cut: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for (src_idx, body_name, change) in &raw_tier2 {
        if let ExternalBodyChange::Freeze { feat_name, .. } = change {
            fold_cut
                .entry(body_name.clone())
                .and_modify(|prev| {
                    if *src_idx > prev.0 {
                        *prev = (*src_idx, feat_name.clone());
                    }
                })
                .or_insert((*src_idx, feat_name.clone()));
        }
    }

    let src_idx_of: HashMap<u64, usize> = source.features.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    let touched_of: HashMap<u64, BTreeSet<String>> =
        candidate_feats.iter().map(|f| (f.id, feature_touched_bodies(f, origin, selected, &brought, &source_body_comp))).collect();
    let final_state = origin.model.state();

    let mut needed: BTreeSet<u64> = BTreeSet::new();
    let mut foldable_solid_ids: BTreeSet<u64> = BTreeSet::new();
    for f in &candidate_feats {
        if is_pure_helper(f) {
            continue;
        }
        let idx = src_idx_of.get(&f.id).copied().unwrap_or(0);
        if matches!(f.kind, FeatureKind::CapturePosition { .. })
            || matches!(&f.kind, FeatureKind::Pattern { components, .. } if !components.is_empty())
        {
            needed.insert(f.id);
            continue;
        }
        if let FeatureKind::BodyTransfer { bodies, .. } = &f.kind {
            let live_reassigned = bodies.iter().any(|b| final_state.body(b.as_ref()).is_some_and(|mb| selected.contains(&source_body_comp(mb))));
            if live_reassigned {
                needed.insert(f.id);
            }
            continue;
        }
        let touched = touched_of.get(&f.id);
        let all_folded_before_cut =
            touched.is_some_and(|set| !set.is_empty() && set.iter().all(|b| fold_cut.get(b).is_some_and(|(cut_idx, _)| idx < *cut_idx)));
        if all_folded_before_cut {
            foldable_solid_ids.insert(f.id);
        } else {
            needed.insert(f.id);
        }
    }

    // Keep pure helpers that are not exclusively consumed by folded solid features.
    let mut consumed_by_foldable: BTreeSet<u64> = BTreeSet::new();
    let mut fold_stack: Vec<u64> = foldable_solid_ids.iter().copied().collect();
    while let Some(fid) = fold_stack.pop() {
        let Some(feat) = candidate_feats.iter().find(|f| f.id == fid) else { continue };
        for dep_id in collect_direct_dep_ids(feat) {
            if candidate_feats.iter().find(|f| f.id == dep_id).is_some_and(is_pure_helper) && consumed_by_foldable.insert(dep_id) {
                fold_stack.push(dep_id);
            }
        }
    }
    for f in &candidate_feats {
        if is_pure_helper(f) && !consumed_by_foldable.contains(&f.id) {
            needed.insert(f.id);
        }
    }

    let mut earliest_precut_read: BTreeMap<String, usize> = BTreeMap::new();
    loop {
        let mut changed = false;
        let current_needed: Vec<u64> = needed.iter().copied().collect();
        for g_id in current_needed {
            let Some(g) = candidate_feats.iter().find(|f| f.id == g_id) else { continue };
            let g_idx = src_idx_of.get(&g_id).copied().unwrap_or(0);
            let direct_ids = collect_direct_dep_ids(g);
            let direct_names: BTreeSet<String> = g.kind.referenced_feature_names().into_iter().collect();
            let carry_leave: BTreeSet<u64> = match &g.kind {
                FeatureKind::Move { carry, leave, .. } => carry.iter().chain(leave).map(|id| id.0).collect(),
                _ => BTreeSet::new(),
            };
            let mut g_expr_refs: BTreeSet<String> = BTreeSet::new();
            let mut exprs = Vec::new();
            collect_feature_exprs(g, &mut exprs);
            for expr in exprs {
                g_expr_refs.extend(solidcraft_doc::expr::references(expr));
            }
            for h in &candidate_feats {
                if needed.contains(&h.id) {
                    continue;
                }
                let h_idx = src_idx_of.get(&h.id).copied().unwrap_or(0);
                if h_idx >= g_idx {
                    continue;
                }
                let references_param = h.param_names.iter().any(|p| g_expr_refs.contains(p));
                let references_sketch_dim = if let FeatureKind::Sketch { sketch, .. } = &h.kind {
                    sketch.dimension_params().into_iter().chain(sketch.driven_dimension_params()).any(|p| g_expr_refs.contains(p))
                } else {
                    false
                };
                if direct_ids.contains(&h.id)
                    || direct_names.contains(&h.name)
                    || carry_leave.contains(&h.id)
                    || references_param
                    || references_sketch_dim
                {
                    needed.insert(h.id);
                    changed = true;
                }
            }
            for b in feature_read_bodies(g) {
                if let Some((cut_idx, _)) = fold_cut.get(&b)
                    && g_idx < *cut_idx
                {
                    earliest_precut_read.entry(b.clone()).and_modify(|prev| *prev = (*prev).max(g_idx)).or_insert(g_idx);
                    for h in &candidate_feats {
                        let h_idx = src_idx_of.get(&h.id).copied().unwrap_or(0);
                        if h_idx < g_idx && touched_of.get(&h.id).is_some_and(|set| set.contains(&b)) && needed.insert(h.id) {
                            changed = true;
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    let dropped_ids: BTreeSet<u64> = candidate_feats.iter().filter(|f| !needed.contains(&f.id)).map(|f| f.id).collect();
    let plan_feats: Vec<Feature> = candidate_feats.into_iter().filter(|f| needed.contains(&f.id)).collect();
    brought.retain(|id, _| needed.contains(id));

    let mut fold_notices = Vec::new();
    for (body_name, (cut_idx, feat_name)) in &fold_cut {
        let any_dropped = dropped_ids
            .iter()
            .any(|id| src_idx_of.get(id).copied().unwrap_or(usize::MAX) < *cut_idx && touched_of.get(id).is_some_and(|set| set.contains(body_name)));
        if any_dropped {
            fold_notices.push(format!("{body_name} copied as it was after {feat_name}: its earlier features were folded into the copy"));
        } else {
            let any_kept_before = plan_feats.iter().any(|f| {
                !matches!(f.kind, FeatureKind::BodyTransfer { .. })
                    && src_idx_of.get(&f.id).copied().unwrap_or(usize::MAX) < *cut_idx
                    && touched_of.get(&f.id).is_some_and(|set| set.contains(body_name))
            });
            if any_kept_before {
                fold_notices.push(format!("{body_name} copied as it was after {feat_name}: its earlier history was folded into a snapshot"));
            }
        }
    }

    let plan_indices: Vec<usize> = plan_feats.iter().filter_map(|f| src_idx_of.get(&f.id).copied()).collect();
    let mut interval_changes: Vec<BTreeMap<String, ExternalBodyChange>> = vec![BTreeMap::new(); plan_feats.len() + 1];
    for (src_idx, body_name, change) in raw_tier2 {
        if let ExternalBodyChange::Freeze { .. } = &change
            && let Some((cut_idx, _)) = fold_cut.get(&body_name)
            && src_idx < *cut_idx
            && earliest_precut_read.get(&body_name).is_none_or(|&read_idx| src_idx > read_idx)
        {
            continue;
        }
        let slot = plan_indices.partition_point(|&i| i < src_idx);
        if let Some(map) = interval_changes.get_mut(slot) {
            map.insert(body_name, change);
        }
    }
    let mut first_external_creation_slot = BTreeMap::new();
    for (body_name, src_idx) in first_external_creation_src_idx {
        first_external_creation_slot.insert(body_name, plan_indices.partition_point(|&i| i < src_idx));
    }

    ExternalPlan { plan_feats, brought, interval_changes, first_external_creation_slot, fold_notices }
}

pub(super) fn prepare_brought_kind(kind: &mut FeatureKind, info: &BroughtExternal, cloned_feature_ids: Option<&BTreeSet<u64>>) {
    let body_list: Vec<BodyName> = info.affected_bodies.iter().cloned().map(BodyName).collect();
    match kind {
        FeatureKind::Move { bodies, carry, leave, .. } => {
            if !info.affected_bodies.is_empty() {
                *bodies = body_list;
            }
            if let Some(kept) = cloned_feature_ids {
                carry.retain(|id| kept.contains(&id.0));
                leave.retain(|id| kept.contains(&id.0));
            }
        }
        FeatureKind::Remove { bodies, .. } | FeatureKind::Scale { bodies, .. } | FeatureKind::Align { bodies, .. } => {
            if !info.affected_bodies.is_empty() {
                *bodies = body_list;
            }
        }
        FeatureKind::Fillet { body, .. }
        | FeatureKind::Chamfer { body, .. }
        | FeatureKind::VertexChamfer { body, .. }
        | FeatureKind::Shell { body, .. }
        | FeatureKind::OffsetFace { body, .. }
        | FeatureKind::DeleteFace { body, .. }
        | FeatureKind::Dome { body, .. }
        | FeatureKind::Dogbone { body, .. }
        | FeatureKind::Draft { body, .. }
        | FeatureKind::ReplaceFace { body, .. }
        | FeatureKind::Boss { body, .. }
        | FeatureKind::Lip { body, .. }
        | FeatureKind::SnapFit { body, .. }
        | FeatureKind::Rest { body, .. } => {
            if body.is_none()
                && let [only] = info.affected_bodies.as_slice()
            {
                *body = Some(BodyName(only.clone()));
            }
        }
        FeatureKind::SplitFace { body, face_bodies, .. } if face_bodies.is_empty() && body.is_none() => {
            if let [only] = info.affected_bodies.as_slice() {
                *body = Some(BodyName(only.clone()));
            }
        }
        _ => {}
    }
}

/// How the frame of body `name` changes when the feature that made it is brought along: what a pick
/// kept on that body (`picks_on_bodies`) moves by. `None` for a body that is not brought.
fn brought_body_delta(before: &solidcraft_doc::ModelState, brought: &BTreeMap<u64, BroughtExternal>, name: &str) -> Option<Mat> {
    brought.get(&before.body(name)?.feature)?.frame_delta
}

pub(super) fn prepare_brought_feature(
    f: &mut Feature,
    old: &Feature,
    info: &BroughtExternal,
    source: &Document,
    before: &solidcraft_doc::ModelState,
    features: &BTreeMap<u64, u64>,
    brought: &BTreeMap<u64, BroughtExternal>,
) -> crate::Result<()> {
    let cloned_ids: BTreeSet<u64> = features.keys().copied().collect();
    prepare_brought_kind(&mut f.kind, info, Some(&cloned_ids));
    if matches!(
        &f.kind,
        FeatureKind::Hole { .. }
            | FeatureKind::Box { .. }
            | FeatureKind::Cylinder { .. }
            | FeatureKind::Sphere { .. }
            | FeatureKind::Torus { .. }
            | FeatureKind::Cone { .. }
            | FeatureKind::Wedge { .. }
            | FeatureKind::Extrude { .. }
            | FeatureKind::Revolve { .. }
            | FeatureKind::Loft { .. }
            | FeatureKind::Sweep { .. }
            | FeatureKind::Pipe { .. }
            | FeatureKind::SolidSweep { .. }
            | FeatureKind::Coil { .. }
    ) && !info.affected_bodies.is_empty()
    {
        f.participants = info.affected_bodies.clone();
        f.participant_features.retain(|id| cloned_ids.contains(&id.0));
    }
    let body_delta = |name: &str| brought_body_delta(before, brought, name);
    if let Some(delta) = info.frame_delta
        && !solidcraft_doc::is_identity(&delta)
    {
        match &mut f.kind {
            FeatureKind::Sketch { plane, .. } | FeatureKind::ConstructionPlane { plane } | FeatureKind::Mirror { plane, .. } => {
                super::super::clipboard::explicit_planes(plane);
            }
            _ => {}
        }
        f.kind.transform_geometry_with_bodies(&delta, &body_delta);
        let dep_delta = |id: u64| brought.get(&id).and_then(|b| b.frame_delta).unwrap_or(solidcraft_doc::IDENTITY);
        match &mut f.kind {
            FeatureKind::Sketch { plane, sketch } => {
                solidcraft_doc::project::reframe_link_sketch_placements(sketch, &delta, dep_delta)?;
                solidcraft_doc::reframe_plane_placements(plane, &delta, dep_delta)?;
            }
            FeatureKind::ConstructionPlane { plane } => {
                solidcraft_doc::reframe_plane_placements(plane, &delta, dep_delta)?;
            }
            _ => {}
        }
    } else if f.kind.keeps_picks_on_bodies() {
        f.kind.transform_geometry_with_bodies(&solidcraft_doc::IDENTITY, &body_delta);
    }
    if let Some(m) = f.profile_frame
        && let Some(read) = solidcraft_doc::frame_source(source, before, old.component, &old.kind)
    {
        let old_o = read.component;
        let delta = info.frame_delta.unwrap_or(solidcraft_doc::IDENTITY);
        let sketch_brought = read.feature.and_then(|id| brought.get(&id));
        let new_o = sketch_brought.map_or(old_o, |b| b.target_comp);
        let old_lca = source.common_ancestor(old.component, old_o);
        let new_lca = source.common_ancestor(info.target_comp, new_o);
        let old_owner_in_lca = source.component_transform_in(old_o, old_lca);
        let new_owner_in_lca = source.component_transform_in(new_o, new_lca);
        let sketch_delta = if let Some(b) = sketch_brought { b.frame_delta.unwrap_or(solidcraft_doc::IDENTITY) } else { solidcraft_doc::IDENTITY };
        let updated = solidcraft_doc::mat_inverse(&old_owner_in_lca)
            .and_then(|inv_old_o| {
                solidcraft_doc::mat_inverse(&delta).map(|inv_d| {
                    solidcraft_doc::mat_mul(
                        &solidcraft_doc::mat_mul(&new_owner_in_lca, &sketch_delta),
                        &solidcraft_doc::mat_mul(&inv_old_o, &solidcraft_doc::mat_mul(&m, &inv_d)),
                    )
                })
            })
            .filter(solidcraft_doc::is_placement)
            .unwrap_or(m);
        f.profile_frame = if new_o == info.target_comp && solidcraft_doc::is_identity(&updated) { None } else { Some(updated) };
    }
    if let FeatureKind::Move { carry, leave, .. } = &mut f.kind {
        let kept_ids: BTreeSet<FeatureId> = features.keys().copied().map(FeatureId).collect();
        carry.retain(|id| kept_ids.contains(id));
        leave.retain(|id| kept_ids.contains(id));
    }
    Ok(())
}

pub(super) fn rebase_owned_profile_frame(
    f: &mut Feature,
    old: &Feature,
    source: &Document,
    before: &solidcraft_doc::ModelState,
    brought: &BTreeMap<u64, BroughtExternal>,
) {
    if f.kind.keeps_picks_on_bodies() {
        f.kind.transform_geometry_with_bodies(&solidcraft_doc::IDENTITY, &|name| brought_body_delta(before, brought, name));
    }
    if let Some(m) = f.profile_frame
        && let Some(read) = solidcraft_doc::frame_source(source, before, old.component, &old.kind)
        && let Some(sketch_brought) = read.feature.and_then(|id| brought.get(&id))
    {
        let old_o = read.component;
        let new_o = sketch_brought.target_comp;
        let old_lca = source.common_ancestor(old.component, old_o);
        let new_lca = source.common_ancestor(old.component, new_o);
        let old_owner_in_lca = source.component_transform_in(old_o, old_lca);
        let new_owner_in_lca = source.component_transform_in(new_o, new_lca);
        let sketch_delta = sketch_brought.frame_delta.unwrap_or(solidcraft_doc::IDENTITY);
        let updated = solidcraft_doc::mat_inverse(&old_owner_in_lca)
            .map(|inv_old_o| {
                solidcraft_doc::mat_mul(&solidcraft_doc::mat_mul(&new_owner_in_lca, &sketch_delta), &solidcraft_doc::mat_mul(&inv_old_o, &m))
            })
            .filter(solidcraft_doc::is_placement)
            .unwrap_or(m);
        f.profile_frame = if new_o == old.component && solidcraft_doc::is_identity(&updated) { None } else { Some(updated) };
    }
}
