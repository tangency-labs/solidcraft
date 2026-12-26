//! Static two-plate assembly projection. All references resolve inside the
//! validated package. A native save must preserve the original assembly text.
use super::part_model;
use cad_values::Vec3;
use solidcraft_doc::{
    Document, FeatureId, FeatureKind, ModelState,
    joints::{self, Joint, JointKind, JointOrigin, NamedOrigin, Snap},
    part_source::PartSource,
};
use solidscript_lab::{Argument, DefinitionKind, Dialect, ExprId, ExprKind, Item, Kind, SourceFile, edit, parse_file, plan, split_quantity};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;

struct Reader<'a> {
    package: &'a PartSource,
    file: SourceFile,
}

impl Reader<'_> {
    fn kind(&self, id: ExprId) -> Result<&ExprKind> {
        self.file.expressions.get(id).map(|e| &e.kind).ok_or_else(|| "invalid expression".into())
    }

    fn text(&self, id: ExprId) -> Result<&str> {
        self.file.expressions.get(id).and_then(|e| self.package.root.get(e.span.clone())).ok_or_else(|| "invalid source range".into())
    }

    fn call(&self, item: &Item, kind: Kind, name: &str) -> Result<&[Argument]> {
        if item.kind == kind
            && let [id] = item.values.as_slice()
            && let ExprKind::Call { callee, args } = self.kind(*id)?
            && self.text(*callee)? == name
        {
            return Ok(args);
        }
        Err(format!("expected {name} at byte {}", item.span.start))
    }

    fn module(&self, item: &Item) -> Result<String> {
        let [path, changes @ ..] = self.call(item, Kind::Use, "part")? else { return Err("missing part path".into()) };
        let key = self.text(path.value)?.strip_prefix('"').and_then(|s| s.strip_suffix('"')).ok_or("expected a quoted module path")?;
        let original = self.package.modules.get(key).ok_or_else(|| format!("missing packaged part {key}"))?;
        let mut text = original.clone();
        if changes.len() > 32 {
            return Err("too many part overrides".into());
        }
        if !changes.is_empty() {
            let file = parse_file(&text).map_err(|e| e.to_string())?;
            let [def] = file.definitions.as_slice() else { return Err("expected one linked definition".into()) };
            for change in changes {
                let name = change.label.as_deref().ok_or("expected a named parameter override")?;
                let field = def.items.iter().find(|i| i.kind == Kind::Param && i.name == name).ok_or("unknown override")?;
                let field_text = original.get(field.rhs.clone()).ok_or("invalid field range")?;
                let (_, unit) = split_quantity(field_text).ok_or("expected literal parameter")?;
                let (number, suffix) = split_quantity(self.text(change.value)?).ok_or("expected literal override")?;
                if suffix != unit {
                    return Err(format!("override for {name} must use its original unit"));
                }
                text = edit::set_literal(&text, &text, &format!("{}.{name}", def.name), number).map_err(|e| e.to_string())?;
            }
        }
        Ok(text)
    }

    fn component(&self, doc: &mut Document, item: &Item, endpoint: ExprId) -> Result<JointOrigin> {
        let ExprKind::Index { base, index } = self.kind(endpoint)? else { return Err("expected a named indexed frame".into()) };
        let ExprKind::Member { base: owner, member } = self.kind(*base)? else { return Err("expected component.frame[index]".into()) };
        if self.text(*owner)? != item.name {
            return Err("joint ends must follow use order".into());
        }
        let slot = self.text(*index)?.parse::<usize>().map_err(|_| "invalid frame index")?;
        let text = self.module(item)?;
        let plan = plan::plate(&text)?;
        let holes = plan.holes.ok_or("joint requires a frame on a set of holes")?;
        if holes.frame.as_ref() != Some(member) {
            return Err("unknown joint frame".into());
        }
        let &[x, y] = holes.centers.get(slot).ok_or("frame index out of range")?;
        let component = doc.add_component(Some(&item.name), 0).map_err(|e| e.to_string())?;
        let occurrence = doc.occurrence_of(component).ok_or("missing component placement")?.id;
        let mut local = part_model::document(&text)?;
        // Use the document refactorer, so feature expressions follow the
        // correct parameter even for two variants of one packaged part.
        if local.params.len() > 64 || item.name.len() > 128 {
            return Err("component exceeds assembly projection budget".into());
        }
        for (name, _) in plan.params {
            let scoped = format!("{}_{}", item.name, name);
            if doc.params.iter().any(|p| p.name == scoped) {
                return Err("ambiguous component parameter".into());
            }
            local.rename_param(&name, &scoped).map_err(|e| e.to_string())?;
        }
        for p in local.params {
            doc.set_param(&p.name, &p.expr, Some(&p.unit), None).map_err(|e| e.to_string())?;
        }
        let mut ids = BTreeMap::new();
        for mut f in local.features {
            match &mut f.kind {
                FeatureKind::Box { .. } => {}
                FeatureKind::Hole { position_in_component, .. } => *position_in_component = true,
                FeatureKind::Pattern { features, .. } => {
                    for FeatureId(seed) in features {
                        *seed = *ids.get(seed).ok_or("missing local pattern seed")?;
                    }
                }
                _ => return Err("unsupported component feature".into()),
            }
            let id = doc.add_feature_in(f.kind, Some(&f.name), component).map_err(|e| e.to_string())?;
            if !f.body_names.is_empty() {
                let added = doc.features.iter_mut().find(|feature| feature.id == id).ok_or("missing component stock")?;
                added.body_names = f.body_names.iter().map(|stock| format!("{}.{stock}", item.name)).collect();
            }
            ids.insert(f.id, id);
        }
        let snap = Snap::Frame { origin: Vec3::new(x, y, plan.size[2]), z: Vec3::Z, x: Some(Vec3::X) };
        let origin = JointOrigin::new(occurrence, snap);
        doc.assembly.origins.push(NamedOrigin { name: format!("{}.{member}[{slot}]", item.name), origin: origin.clone(), export_frame: false });
        Ok(origin)
    }

    fn angle(&self, id: ExprId, unit: &str) -> Result<f64> {
        let (number, actual) = split_quantity(self.text(id)?).ok_or("expected a literal angle")?;
        let value = number.parse::<f64>().map_err(|_| "invalid angle")?;
        if actual != unit || !value.is_finite() {
            return Err("expected a finite angle with the range unit at the end".into());
        }
        Ok(value.to_radians())
    }

    fn validate_pose(&self, poses: &[Item], joint: &str, angle: f64) -> Result<()> {
        if poses.is_empty() {
            return Ok(());
        }
        // A named rest pose is retained verbatim in the source. A different
        // pose would require another solved state, outside this projection.
        if let [pose] = poses
            && pose.kind == Kind::Pose
            && let [id] = pose.values.as_slice()
            && let ExprKind::List(entries) = self.kind(*id)?
            && let [pair] = entries.as_slice()
            && let ExprKind::Binary { left, op, right } = self.kind(*pair)?
            && op == ":"
            && self.text(*left)? == joint
            && self.angle(*right, "deg")? == angle
        {
            return Ok(());
        }
        Err("only a single pose matching the active joint angle is supported".into())
    }
}

pub(super) fn document(source: &PartSource) -> Result<Document> {
    let reader = Reader { package: source, file: parse_file(&source.root).map_err(|e| e.to_string())? };
    let [root] = reader.file.definitions.as_slice() else { return Err("expected a single assembly".into()) };
    if reader.file.dialect != Dialect::Partdown3 || root.kind != DefinitionKind::Assembly {
        return Err("expected a Partdown 3 assembly".into());
    }
    if root.items.iter().any(|item| matches!(item.kind, Kind::Check | Kind::Require)) {
        return Err("native Partdown assembly checks are unsupported. No collision or clearance result was computed".into());
    }
    let [first, second, pivot, poses @ ..] = root.items.as_slice() else { return Err("expected two plates and one revolute joint".into()) };
    let [a, b, limit, at] = reader.call(pivot, Kind::Joint, "revolute")? else { return Err("expected revolute(a,b,limit: ...,at: ...)".into()) };
    if a.label.is_some() || b.label.is_some() || limit.label.as_deref() != Some("limit") || at.label.as_deref() != Some("at") {
        return Err("expected two positional frames, limit and at".into());
    }
    let ExprKind::Binary { left, op, right } = reader.kind(limit.value)? else { return Err("expected angular limits".into()) };
    let low = reader.angle(*left, "")?;
    let high = reader.angle(*right, "deg")?;
    let angle = reader.angle(at.value, "deg")?;
    if op != ".." || !(low..=high).contains(&angle) {
        return Err("invalid revolute limits or angle outside limits".into());
    }
    reader.validate_pose(poses, &pivot.name, angle)?;

    let mut doc = Document::new(&root.name);
    let a = reader.component(&mut doc, first, a.value)?;
    let b = reader.component(&mut doc, second, b.value)?;
    let moving = b.occurrence;
    let id = doc.allocate_id().map_err(|e| e.to_string())?;
    doc.assembly.joints.push(Joint {
        id,
        name: pivot.name.clone(),
        kind: JointKind::Revolute,
        a,
        b,
        values: vec![angle],
        limits: vec![Some((low, high))],
        flip: false,
        offset: 0.,
        angle: 0.,
        suppressed: false,
        exprs: Default::default(),
        offset_xy: [0.; 2],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
    });
    // All joint origins are explicit occurrence-local frames, so solving
    // placement requires neither a body query nor an initial geometry build.
    let solution = joints::solve(&doc, &ModelState::default());
    if !solution.errors.is_empty() || !solution.conflicts.is_empty() || !solution.world.contains_key(&moving) {
        return Err("could not solve Partdown assembly".into());
    }
    doc.apply_joint_solution(&solution);
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = include_str!("../../tests/partdown/fixture.asm");
    const STRIP: &str = include_str!("../../tests/partdown/strip.part");

    fn package() -> PartSource {
        PartSource {
            root: ROOT.replace("    check no_collisions(sweep: [])\n", ""),
            modules: BTreeMap::from([("strip.part".into(), STRIP.into())]),
            ..Default::default()
        }
    }

    #[test]
    fn two_pitch_variants_align_their_named_top_frames() {
        let source = package();
        let doc = document(&source).unwrap();
        assert_eq!(doc, document(&source).unwrap());
        let [lower, upper] = doc.occurrences.as_slice() else { panic!("expected two placements") };
        assert!(lower.grounded && !upper.grounded);
        assert_ne!(lower.component, upper.component);
        assert_eq!(doc.assembly.joints.len(), 1);
        assert_eq!(doc.assembly.joints[0].name, "pivot");
        assert_eq!(doc.assembly.origins.len(), 2);
        // The first holes are 32 and 36 mm left of each center. Both axes
        // start at the top, so at rest the second plate meets z=6 upside down.
        let p = solidcraft_doc::apply_point(&upper.transform, Vec3::new(-36., 0., 6.));
        assert_eq!(p, Vec3::new(-32., 0., 6.));
        assert_eq!(solidcraft_doc::apply_point(&upper.transform, Vec3::ZERO), Vec3::new(4., 0., 12.));
        assert_eq!(source.modules["strip.part"], STRIP);
    }

    #[test]
    fn assembly_projection_never_claims_an_unchecked_result() {
        let mut source = package();
        source.root = ROOT.to_owned();
        assert!(document(&source).unwrap_err().contains("checks are unsupported"));
        for (from, to) in [
            ("18 mm", "88 mm"),
            ("18 mm", "18 cm"),
            ("upper.mount[0]", "upper.mount[5]"),
            ("lower.mount[0]", "lower.other[0]"),
            ("at: 0 deg", "at: 90 deg"),
            ("pivot: 0 deg", "pivot: 20 deg"),
            ("revolute", "fixed"),
            ("strip.part", "missing.part"),
        ] {
            let mut source = package();
            source.root = source.root.replace(from, to);
            assert!(document(&source).is_err(), "{to}");
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn the_native_history_builds_one_stock_per_component() {
        let doc = document(&package()).unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        assert!(model.param_errors.is_empty());
        assert_eq!(model.state().bodies.len(), 2);
    }
}
