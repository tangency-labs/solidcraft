//! STEP products keep the file's placements. A source replacement starts
//! in its original product's own coordinates. All selections are local to
//! one use statement, even if several uses reference the same asset.
use super::*;
use solidcraft_kernel::StepNode;

fn identifier(label: &str) -> Result<String> {
    let mut out = String::new();
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    let key = out.trim_end_matches('_');
    if key.is_empty() || key.len() > 128 {
        return Err("invalid STEP product name".into());
    }
    Ok(key.to_string())
}

fn placement_map(nodes: &[StepNode]) -> Result<BTreeMap<usize, Mat>> {
    let mut stack = nodes.iter().map(|n| (n, IDENTITY)).collect::<Vec<_>>();
    let mut placements = BTreeMap::new();
    while let Some((node, parent)) = stack.pop() {
        if !node.left_out.is_empty() {
            return Err("STEP contains omitted products".into());
        }
        let here = mat_mul(&parent, &node.transform);
        if !solidcraft_doc::is_placement(&here) {
            return Err("non-rigid STEP product placement".into());
        }
        for &index in &node.bodies {
            if placements.insert(index, here).is_some() {
                return Err("ambiguous STEP body placement".into());
            }
        }
        stack.extend(node.children.iter().map(|n| (n, here)));
    }
    Ok(placements)
}

struct Slots {
    names: Vec<String>,
    indices: BTreeMap<String, Vec<usize>>,
}

impl Slots {
    fn read(import: &solidcraft_kernel::StepImport) -> Result<Self> {
        let mut indices = BTreeMap::<String, Vec<usize>>::new();
        let mut names = Vec::new();
        for (index, body) in import.bodies.iter().enumerate() {
            let raw = if body.path.len() > 1 { body.path.last().unwrap_or(&body.name) } else { &body.name };
            let key = identifier(raw)?;
            let group = indices.entry(key.clone()).or_default();
            group.push(index);
            names.push(key);
        }
        let mut aliases = Vec::new();
        for (key, group) in &indices {
            for (copy, &index) in group.iter().enumerate() {
                let indexed = format!("{key}[{copy}]");
                if group.len() > 1 {
                    *names.get_mut(index).ok_or("missing STEP product")? = indexed.clone();
                }
                aliases.push((indexed, vec![index]));
            }
        }
        indices.extend(aliases);
        Ok(Self { names, indices })
    }

    fn get(&self, key: &str) -> Result<&[usize]> {
        self.indices.get(key).map(Vec::as_slice).ok_or_else(|| format!("unknown STEP product {key}"))
    }
}

impl Reader<'_> {
    fn members(&self, slots: &Slots, id: ExprId) -> Result<BTreeSet<usize>> {
        let mut selected = BTreeSet::new();
        for &expr in self.list(id)? {
            for &index in slots.get(self.text(expr)?)? {
                if !selected.insert(index) {
                    return Err("repeated STEP selection".into());
                }
            }
        }
        Ok(selected)
    }

    fn replacements(&self, slots: &Slots, id: ExprId) -> Result<BTreeMap<usize, ExprId>> {
        let mut selected = BTreeMap::new();
        for &expr in self.list(id)? {
            let ExprKind::Binary { left, op, right } = self.kind(expr)? else { return Err("expected replacement pair".into()) };
            if op != ":" || self.call(*right)?.0 != "part" {
                return Err("expected named part replacement".into());
            }
            for &index in slots.get(self.text(*left)?)? {
                if selected.insert(index, *right).is_some() {
                    return Err("repeated replacement".into());
                }
            }
        }
        Ok(selected)
    }

    fn material_value(&self, doc: &mut Document, id: ExprId) -> Result<String> {
        let (label, density) = match self.kind(id)? {
            ExprKind::String => (id, None),
            ExprKind::List(entries) => {
                let &[label, density] = entries.as_slice() else { return Err("expected a material and its density".into()) };
                (label, Some(self.evaluator()?.in_unit(density, "g/cm3")?))
            }
            _ => return Err("expected material name".into()),
        };
        let name = serde_json::from_str::<String>(self.text(label)?).map_err(|e| e.to_string())?;
        part_history::material(doc, name, density)
    }

    fn step_materials(&self, doc: &mut Document, slots: &Slots, id: ExprId) -> Result<BTreeMap<usize, String>> {
        let items = if let ExprKind::List(entries) = self.kind(id)? {
            if entries.len() == 2 && matches!(self.kind(entries[0])?, ExprKind::String) && matches!(self.kind(entries[1])?, ExprKind::Number) {
                vec![id]
            } else {
                entries.clone()
            }
        } else {
            vec![id]
        };
        let mut default = None;
        let mut assigned = BTreeMap::new();
        for item in items {
            if let ExprKind::Binary { left, right, op } = self.kind(item)?
                && op == ":"
            {
                let material = self.material_value(doc, *right)?;
                for &index in slots.get(self.text(*left)?)? {
                    if assigned.insert(index, material.clone()).is_some() {
                        return Err("repeated STEP material".into());
                    }
                }
            } else if default.replace(self.material_value(doc, item)?).is_some() {
                return Err("repeated STEP default material".into());
            }
        }
        if let Some(default) = default {
            for i in 0..slots.names.len() {
                assigned.entry(i).or_insert_with(|| default.clone());
            }
        }
        Ok(assigned)
    }

    pub(super) fn step(&self, doc: &mut Document, frames: &mut parts::Frames, alias: &str, args: &[Argument]) -> Result<()> {
        let [path, tail @ ..] = args else { return Err("assembly needs a STEP resource".into()) };
        let key = serde_json::from_str::<String>(self.text(path.value)?).map_err(|e| e.to_string())?;
        let key = solidscript_lab::links::resolve("document.part", &key)?;
        if path.label.is_some() || !key.rsplit_once('.').is_some_and(|(_, s)| s.eq_ignore_ascii_case("step") || s.eq_ignore_ascii_case("stp")) {
            return Err("expected a STEP assembly".into());
        }
        let bytes = self.package.assets.get(&key).ok_or_else(|| format!("missing packaged STEP asset {key}"))?;
        frames.step_bytes = frames.step_bytes.saturating_add(bytes.len());
        if frames.step_bytes > 128 << 20 || alias.len() > 128 {
            return Err("STEP assembly input too large".into());
        }
        let mut opts = options(tail)?;
        let mut feature = crate::step_import_feature(bytes, &key).map_err(|e| e.to_string())?;
        let import = &feature.import;
        if import.bodies.is_empty() || import.bodies.len() > 4096 {
            return Err("unsupported STEP assembly size".into());
        }
        let slots = Slots::read(import)?;
        let placements = placement_map(&import.tree)?;
        let mut kept = opts.remove("only").map(|id| self.members(&slots, id)).transpose()?.unwrap_or_else(|| (0..slots.names.len()).collect());
        if let Some(id) = opts.remove("without") {
            for n in self.members(&slots, id)? {
                kept.remove(&n);
            }
        }
        let replacements = opts.remove("replace").map(|id| self.replacements(&slots, id)).transpose()?.unwrap_or_default();
        if replacements.keys().any(|i| !kept.contains(i)) {
            return Err("replacement of omitted STEP member".into());
        }
        let materials = opts.remove("material").map(|id| self.step_materials(doc, &slots, id)).transpose()?.unwrap_or_default();
        consumed(&opts)?;
        if kept.is_empty() || doc.occurrences.len() + kept.len() + 1 > 128 {
            return Err("invalid number of STEP occurrences".into());
        }
        let group = doc.add_component(Some(alias), 0).map_err(|e| e.to_string())?;
        let occ = doc.occurrence_of(group).ok_or("missing STEP assembly occurrence")?.id;
        frames.frame(&format!("{alias}.world"), occ, IDENTITY)?;
        frames.step_roots.insert(alias.to_owned(), occ);

        let mut pins = vec![String::new(); slots.names.len()];
        let FeatureKind::Import { skip, .. } = &mut feature.kind else { return Err("not a STEP import".into()) };
        if !skip.is_empty() {
            return Err("filtered STEP imports cannot be reused as assemblies".into());
        }
        for (i, b) in import.bodies.iter().enumerate() {
            if !kept.contains(&i) {
                skip.push(i as u64);
                continue;
            }
            let label = slots.names.get(i).ok_or("missing STEP name")?;
            let name = format!("{alias}.{label}");
            let child = doc.add_component(Some(&name), group).map_err(|e| e.to_string())?;
            if let Some(&replacement) = replacements.get(&i) {
                skip.push(i as u64);
                let (source, copies) = self.module_call(replacement, frames)?;
                let local = part_history::document(&source)?;
                if copies != 1 || !local.occurrences.is_empty() || local.features.len() + doc.features.len() > 2048 {
                    return Err("invalid STEP replacement history".into());
                }
                let placement = if import.tree.is_empty() { IDENTITY } else { *placements.get(&i).ok_or("missing replacement placement")? };
                doc.occurrences.iter_mut().find(|o| o.component == child).ok_or("missing replacement occurrence")?.transform = placement;
                parts::transfer(doc, child, &name, local)?;
            } else {
                if !b.closed || b.refused.is_some() {
                    return Err(format!("{name} is not a closed solid"));
                }
                *pins.get_mut(i).ok_or("missing STEP slot")? = name.clone();
                if let Some(material) = materials.get(&i) {
                    doc.materials.insert(name.clone(), material.clone());
                }
                doc.body_components.insert(name, child);
            }
        }
        if skip.len() < slots.names.len() {
            let id = doc.add_feature_in(feature.kind, Some(alias), group).map_err(|e| e.to_string())?;
            doc.feature_mut(id).ok_or("missing STEP import")?.body_names = pins;
        }
        Ok(())
    }
}
#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;
    use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

    // Generated test data: simple solids with product labels and placements.
    // The source document never reads any external CAD file.
    fn enclosure() -> String {
        let block = box_solid(Vec3::ZERO, Vec3::new(8., 8., 5.)).unwrap();
        let product = |name: &str| ExportProduct {
            name: name.into(),
            part_number: String::new(),
            revision: String::new(),
            bodies: vec![ExportBody { body: &block, name: name.into(), color: None }],
            children: vec![],
        };
        let mut root = product("Stand-in");
        root.bodies.clear();
        for (n, x) in [10., 22., 32., 44., 56.].into_iter().enumerate() {
            let mut mat = IDENTITY;
            mat[3][0] = x;
            root.children.push(((n + 1).min(3), mat, format!("Unit {}", n + 1)));
        }
        step_export_products(&[root, product("Mount"), product("Lid"), product("Cap screw")], 0, &StepHeader::default()).unwrap()
    }

    fn package() -> PartSource {
        let panel = r#"partdown 3
part "New panel" {
    sketch profile on xy { boundary = rect(4 mm, 6 mm) }
    plate = extrude(profile, 3 mm)
}"#;
        let source = r#"partdown 3
assembly "Housing test" {
    use housing = assembly("housing.step", replace: [mount: part("panel.part")], without: [lid, cap_screw[2]])
    use cover = assembly("housing.step", only: [lid])
    frame raised = place(origin: [0, 0, 7 mm], z: [0, 0, 1], x: [1, 0, 0])
    joint attach = fixed(raised, cover.world, same_way: true)
    check clearance(housing.mount, cover.lid) > 4 mm
    check size.z > 11 mm
}"#;
        PartSource {
            root: source.into(),
            modules: BTreeMap::from([("panel.part".into(), panel.into())]),
            assets: BTreeMap::from([("housing.step".into(), enclosure().into_bytes())]),
            ..Default::default()
        }
    }

    #[test]
    fn replacement_and_filtering_keep_placed_step_products() {
        let source = package();
        let doc = document(&source).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let world = solidcraft_doc::world_state(&doc, &model.state()).unwrap();
        assert_eq!(world.bodies.len(), 4);
        let replacement = world.bodies.iter().find(|b| b.definition_name().starts_with("housing.mount")).unwrap();
        let bbox = replacement.body.exact_bounds().unwrap();
        assert!((bbox.min.x - 8.).abs() < 1e-6 && (bbox.max.x - 12.).abs() < 1e-6, "{bbox:?}");
        assert_eq!(checks(&source, &doc, &model).unwrap().len(), 2);
    }

    #[test]
    fn missing_and_conflicting_selections_fail_closed() {
        for bad in ["cap_screw[3]", "missing", "mount"] {
            let mut source = package();
            source.root = source.root.replace("cap_screw[2]", bad);
            assert!(document(&source).is_err(), "{bad}");
        }
    }
}
