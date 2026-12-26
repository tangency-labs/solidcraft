//! Import native histories into component-local coordinates. A set of copies
//! shares a single component and its feature graph.
use super::*;

#[derive(Default)]
pub(super) struct Frames {
    // Both a named set and each independently addressable index point at
    // attachment frames. Each copy of a part gets its own occurrence id.
    named: BTreeMap<String, Vec<(u64, Mat)>>,
    work: usize,
    pub(super) step_bytes: usize,
    pub(super) step_roots: BTreeMap<String, u64>,
}

impl Frames {
    pub(super) fn frame(&mut self, name: &str, owner: u64, frame: Mat) -> Result<()> {
        if self.named.insert(name.into(), vec![(owner, frame)]).is_some() {
            return Err(format!("duplicate frame {name}"));
        }
        Ok(())
    }

    pub(super) fn resolve(&self, name: &str) -> Result<Vec<(u64, Mat)>> {
        if name == "world" {
            return Ok(vec![(0, IDENTITY)]);
        }
        if let Some((owner, local)) = name.split_once('.')
            && let Some(&occ) = self.step_roots.get(owner)
            && let Some(frames) = self.named.get(local)
            && frames.iter().all(|(id, _)| *id == 0)
        {
            return Ok(frames.iter().map(|(_, frame)| (occ, *frame)).collect());
        }
        self.named.get(name).cloned().ok_or_else(|| format!("unknown frame or index {name}"))
    }

    fn bind(&mut self, name: &str, owners: &[u64], member: &str, group: &[Mat]) -> Result<()> {
        if group.is_empty() || group.len().saturating_mul(owners.len()).saturating_add(self.named.len()) > 8192 {
            return Err("invalid frame set size".into());
        }
        let mut all = Vec::new();
        for (i, &owner) in owners.iter().enumerate() {
            let key = format!("{name}[{i}].{member}");
            let mut set = Vec::new();
            for (slot, &frame) in group.iter().enumerate() {
                self.frame(&format!("{key}[{slot}]"), owner, frame)?;
                self.frame(&format!("{name}.{member}[{}]", all.len()), owner, frame)?;
                set.push((owner, frame));
                all.push((owner, frame));
            }
            self.named.insert(key, set);
        }
        self.named.insert(format!("{name}.{member}"), all);
        Ok(())
    }
}

impl Reader<'_> {
    fn vector(&self, id: ExprId, unit: Unit) -> Result<Vec3> {
        let &[x, y, z] = self.list(id)? else { return Err("expected a three-vector".into()) };
        Ok(Vec3::new(self.number(x, unit)?, self.number(y, unit)?, self.number(z, unit)?))
    }

    pub(super) fn place(&self, id: ExprId) -> Result<Mat> {
        let (name, args) = self.call(id)?;
        if name != "place" {
            return Err("expected place".into());
        }
        let mut opts = options(args)?;
        let origin = self.vector(opts.remove("origin").ok_or("missing origin")?, Unit::Length)?;
        let z = self.vector(opts.remove("z").ok_or("missing Z axis")?, Unit::Unitless)?;
        let x = opts.remove("x").map(|id| self.vector(id, Unit::Unitless)).transpose()?;
        consumed(&opts)?;
        joints::frame_of(origin, z, x).ok_or_else(|| "invalid frame axes".into())
    }

    pub(super) fn module(&self, item: &Item, frames: &mut Frames) -> Result<(PartSource, usize)> {
        self.module_call(value(item)?, frames)
    }

    pub(super) fn module_call(&self, id: ExprId, frames: &mut Frames) -> Result<(PartSource, usize)> {
        let (func, args) = self.call(id)?;
        if func != "part" {
            return Err(format!("unsupported linked definition {func}"));
        }
        let [path, changes @ ..] = args else { return Err("missing part path".into()) };
        if path.label.is_some() || changes.len() > 32 {
            return Err("expected positional path and at most 32 overrides".into());
        }
        let path = serde_json::from_str::<String>(self.text(path.value)?).map_err(|e| e.to_string())?;
        let key = solidscript_lab::links::resolve("document.part", &path)?;
        let original = self.package.modules.get(&key).ok_or_else(|| format!("missing packaged part {key}"))?;
        frames.work = frames.work.saturating_add(original.len().saturating_mul(changes.len() + 1));
        if frames.work > 16 * 1024 * 1024 {
            return Err("assembly module expansion too large".into());
        }
        let mut overrides = options(changes)?;
        let copies = overrides
            .remove("copies")
            .map(|id| self.text(id)?.parse::<usize>().map_err(|_| String::from("invalid copy count")))
            .transpose()?
            .unwrap_or(1);
        if !(1..=128).contains(&copies) {
            return Err("expected 1..128 copies".into());
        }
        let mut text = original.clone();
        if !overrides.is_empty() {
            let file = parse_file(original).map_err(|e| e.to_string())?;
            let [def] = file.definitions.as_slice() else { return Err("expected one linked definition".into()) };
            for (name, id) in overrides {
                let field = def.items.iter().find(|i| i.kind == Kind::Param && i.name == name).ok_or_else(|| format!("unknown override {name}"))?;
                let (_, unit) =
                    split_quantity(original.get(field.rhs.clone()).ok_or("invalid parameter range")?).ok_or("expected literal parameter")?;
                let (number, suffix) = split_quantity(self.text(id)?).ok_or("expected literal override")?;
                if suffix != unit {
                    return Err(format!("override for {name} must use its original unit"));
                }
                text = edit::set_literal(&text, &text, &format!("{}.{name}", def.name), number).map_err(|e| e.to_string())?;
            }
        }
        // A linked part resolves imports against its own directory. Never
        // accidentally read a sibling with the same name at the project root.
        let root = solidscript_lab::links::canonicalize_imports(&key, &text)?;
        let modules = self.package.modules.clone();
        let assets = self.package.assets.clone();
        Ok((PartSource { root, modules, assets, contracts: vec![] }, copies))
    }

    pub(super) fn component(&self, doc: &mut Document, frames: &mut Frames, item: &Item) -> Result<()> {
        let name = &item.name;
        if let ("assembly", args) = self.call(value(item)?)? {
            return self.step(doc, frames, name, args);
        }
        let (source, copies) = self.module(item, frames)?;
        if doc.occurrences.len() + copies > 128 || name.len() > 128 || doc.components.len() >= 64 {
            return Err("assembly too large".into());
        }
        let local = part_history::document(&source)?;
        if !local.occurrences.is_empty() || doc.features.len() + local.features.len() > 2048 {
            return Err("nested or oversized part history".into());
        }
        let component = doc.add_component(Some(name), 0).map_err(|e| e.to_string())?;
        let first = doc.occurrence_of(component).ok_or("missing component placement")?.id;
        let mut owners = vec![first];
        for _ in 1..copies {
            owners.push(doc.add_occurrence(component, 0, IDENTITY).map_err(|e| e.to_string())?);
        }
        for (member, positions) in part_history::frames(&source)? {
            let group = positions
                .into_iter()
                .map(|(o, z, x)| joints::frame_of(o.into(), z.into(), Some(x.into())).ok_or("invalid part frame"))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            frames.bind(name, &owners, &member, &group)?;
        }
        transfer(doc, component, name, local)
    }
}

pub(super) fn transfer(doc: &mut Document, component: u64, name: &str, mut local: Document) -> Result<()> {
    let keys = local.params.iter().filter(|p| !p.model).map(|p| p.name.clone()).collect::<Vec<_>>();
    if keys.len() > 64 {
        return Err("too many component parameters".into());
    }
    for key in keys {
        let scoped = format!("{}_{key}", name.replace(['.', '[', ']'], "_"));
        if doc.params.iter().any(|p| p.name == scoped) {
            return Err("ambiguous component parameter".into());
        }
        local.rename_param(&key, &scoped).map_err(|e| e.to_string())?;
    }
    for p in local.params.into_iter().filter(|p| !p.model) {
        doc.set_param(&p.name, &p.expr, Some(&p.unit), Some(&p.comment)).map_err(|e| e.to_string())?;
    }
    // A missing rule silently falls back to the default sheet thickness.
    // Components may use the same stock label at different thicknesses.
    for mut rule in local.sheet.rules {
        rule.name = format!("{name}.{}", rule.name);
        doc.sheet.rules.push(rule);
    }
    let mut ids = BTreeMap::new();
    let names = local.features.iter().map(|f| (f.name.clone(), format!("{name}.{}", f.name))).collect::<BTreeMap<_, _>>();
    let bodies = local
        .features
        .iter()
        .flat_map(|f| &f.body_names)
        .filter(|s| !s.is_empty())
        .map(|b| (b.clone(), format!("{name}.{b}")))
        .collect::<BTreeMap<_, _>>();
    for mut f in local.features {
        if let FeatureKind::SheetBase { rule: Some(rule), .. } = &mut f.kind {
            *rule = format!("{name}.{rule}");
        }
        if let FeatureKind::Hole { position_in_component, .. } = &mut f.kind {
            *position_in_component = true;
        }
        f.kind.remap_refs(&ids, &names);
        f.kind.remap_bodies(&bodies);
        let label = names.get(&f.name).ok_or("missing local feature name")?;
        let id = doc.add_feature_in(f.kind, Some(label), component).map_err(|e| e.to_string())?;
        let added = doc.features.iter_mut().find(|feature| feature.id == id).ok_or("missing component feature")?;
        added.body_names = f.body_names.into_iter().map(|stock| bodies.get(&stock).cloned().unwrap_or(stock)).collect();
        ids.insert(f.id, id);
    }
    for material in local.user_materials {
        if let Some(existing) = doc.user_material(&material.name) {
            if existing != &material {
                return Err(format!("ambiguous material {}", material.name));
            }
        } else {
            doc.user_materials.push(material);
        }
    }
    for (body, material) in local.materials {
        doc.materials.insert(format!("{name}.{body}"), material);
    }
    for (body, look) in local.appearances.bodies {
        doc.appearances.bodies.insert(format!("{name}.{body}"), look);
    }
    if !local.appearances.faces.is_empty() || !local.appearances.components.is_empty() {
        return Err("unsupported component appearance".into());
    }
    Ok(())
}
