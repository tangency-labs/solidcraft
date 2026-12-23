//! Keep native feature numbers out of source. A row's one-based position is
//! its immutable native ID. Retired rows still own their numbers and dN names.
//! A registry is private to one part lineage. Collapse starts a new one.
use crate::{digest, replay::Input};
use solidcraft_doc::{FeatureKind, PatternKind};
use solidcraft_engine::Session;
use solidscript_lab::{Definition, ExprKind, Item, Kind};
use std::collections::{BTreeMap, HashSet};

type Result<T> = std::result::Result<T, String>;
const VERSION: &str = "solidcraft-ids/1";
const MAX_BYTES: usize = 1024 * 1024;
const MAX_NAMES: usize = 4096;
const MAX_INPUTS: usize = 32;

// One authored linear hole row owns two consecutive, immutable native IDs.
// Only the pattern owns source spellings. Its seed follows it even on undo.
// Neither the suffix nor these internal operation keys are source names.
const LINEAR_HOLE: &str = "solid.hole::linear";
const SEED: &str = "solid.hole::seed";
pub(crate) const SEED_SUFFIX: &str = "::seed";

pub(crate) fn seed_name(name: &str) -> String {
    format!("{name}{SEED_SUFFIX}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    // Empty once removed. A rename changes only this name.
    name: String,
    operation: String,
    // None until the first native replay assigns model input names.
    dimensions: Option<Vec<u64>>,
}

impl Row {
    fn binding(&self) -> &str {
        self.name.strip_suffix(SEED_SUFFIX).unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Registry {
    owner: String,
    source: String,
    rows: Vec<Row>,
    // An explicit reverse rename may restore a spelling to its original ID.
    retired: BTreeMap<String, u64>,
}

// Arrays have fixed arity and no duplicate object keys. Never deserialize an
// engine command, path, feature or executable expression from the sidecar.
type SavedRow = (String, String, Option<Vec<u64>>);
type Saved = (String, String, Vec<SavedRow>, Vec<(String, u64)>);

fn valid_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
}

fn identifier(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

// Changing a driver is an edit. Replacing a cut by a join or substituting
// another imported solid changes the meaning of every face owned by it.
fn operation(input: &Input<'_>, item: &Item) -> Result<String> {
    let (op, args) = input.operation(item)?;
    match op {
        "box" => Ok("solid.box".into()),
        "hole" | "solid.hole" => {
            let at = args.iter().find(|a| a.label.as_deref() == Some("at")).or_else(|| args.get(1).filter(|a| a.label.is_none()));
            if let Some(arg) = at
                && let ExprKind::Call { callee, .. } = input.kind(arg.value)?
                && input.spelling(*callee)? == "linear"
            {
                Ok(LINEAR_HOLE.into())
            } else {
                Err("native hole requires at: linear(...)".into())
            }
        }
        "base" => {
            let [arg] = args else { return Err("base requires one digest".into()) };
            let value = input.spelling(arg.value)?.trim_matches('"');
            if !valid_digest(value) {
                return Err("invalid base digest".into());
            }
            Ok(value.to_owned())
        }
        "solid.cylinder" => {
            let arg = args
                .iter()
                .find(|a| a.label.as_deref() == Some("operation"))
                .or_else(|| args.get(3).filter(|a| a.label.is_none()))
                .ok_or("cylinder requires an operation")?;
            match input.spelling(arg.value)? {
                "\"cut\"" => Ok("solid.cylinder.cut".into()),
                "\"join\"" => Ok("solid.cylinder.join".into()),
                _ => Err("cylinder operation must be cut or join".into()),
            }
        }
        _ => Ok(op.to_owned()),
    }
}

impl Registry {
    pub(crate) fn source_digest(&self) -> &str {
        &self.source
    }

    pub(crate) fn id(&self, name: &str) -> Option<u64> {
        self.rows.iter().position(|r| !name.is_empty() && r.name == name).map(|i| i as u64 + 1)
    }

    fn validate(&self) -> Result<()> {
        if !identifier(&self.owner) || !valid_digest(&self.source) || self.rows.len() > MAX_NAMES || self.retired.len() > MAX_NAMES {
            return Err("invalid or oversized feature registry".into());
        }
        let mut names = HashSet::new();
        let mut former = HashSet::new();
        for (name, id) in &self.retired {
            let row = usize::try_from(*id).ok().and_then(|i| i.checked_sub(1)).and_then(|i| self.rows.get(i));
            if !identifier(name) || row.is_none_or(|r| r.operation == SEED) {
                return Err("invalid retired feature in registry".into());
            }
            former.insert(*id);
        }
        let mut dimensions = HashSet::new();
        for (index, row) in self.rows.iter().enumerate() {
            let seed = row.operation == SEED;
            let linear = row.operation == LINEAR_HOLE;
            if linear != index.checked_sub(1).and_then(|i| self.rows.get(i)).is_some_and(|r| r.operation == SEED) {
                return Err("unpaired hole pattern in registry".into());
            }
            if seed {
                let pattern = self.rows.get(index + 1).ok_or("missing hole pattern in registry")?;
                if pattern.operation != LINEAR_HOLE
                    || row.name.is_empty() != pattern.name.is_empty()
                    || (!row.name.is_empty() && row.name != seed_name(&pattern.name))
                {
                    return Err("invalid hole seed in registry".into());
                }
            } else if row.name.is_empty() {
                if !former.contains(&(index as u64 + 1)) {
                    return Err("missing retired feature in registry".into());
                }
            } else if !identifier(&row.name) || !names.insert(&row.name) || self.retired.contains_key(&row.name) {
                return Err("duplicate, invalid or retired feature name in registry".into());
            }
            let stock = row.operation == "solid.box" || valid_digest(&row.operation);
            if stock != (index == 0) || (stock && row.name.is_empty()) || (!stock && !seed && !linear && !row.operation.split('.').all(identifier)) {
                return Err("invalid stock or operation in registry".into());
            }
            if let Some(slots) = &row.dimensions
                && (slots.len() > MAX_INPUTS || slots.iter().any(|n| *n == 0 || *n > (MAX_NAMES * MAX_INPUTS + 256) as u64 || !dimensions.insert(*n)))
            {
                return Err("invalid or reused model dimension in registry".into());
            }
        }
        if names.len() > 256 {
            return Err("invalid feature history in registry".into());
        }
        Ok(())
    }

    pub(crate) fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let rows: Vec<_> = self.rows.iter().map(|r| (&r.name, &r.operation, &r.dimensions)).collect();
        let retired: Vec<_> = self.retired.iter().collect();
        let data = serde_json::to_vec(&(&self.owner, &self.source, rows, retired)).map_err(|e| e.to_string())?;
        let mut bytes = format!("{VERSION} {}\n", digest(&data)).into_bytes();
        bytes.extend(data);
        if bytes.len() > MAX_BYTES {
            return Err("feature registry exceeds 1 MiB".into());
        }
        Ok(bytes)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err("feature registry exceeds 1 MiB".into());
        }
        let (header, data) = std::str::from_utf8(bytes).map_err(|e| e.to_string())?.split_once('\n').ok_or("missing feature registry header")?;
        // Integrity against truncation and accidental edits. Validate contents
        // independently even when the checksum matches.
        if header != format!("{VERSION} {}", digest(data.as_bytes())) {
            return Err("unknown version or damaged feature registry".into());
        }
        let (owner, source, entries, retired): Saved = serde_json::from_str(data).map_err(|e| format!("invalid feature registry: {e}"))?;
        if retired.len() > MAX_NAMES || !retired.iter().map(|(name, _)| name).is_sorted_by(|a, b| a < b) {
            return Err("invalid retired names in registry".into());
        }
        let rows = entries.into_iter().map(|(name, operation, dimensions)| Row { name, operation, dimensions }).collect();
        let registry = Self { owner, source, rows, retired: retired.into_iter().collect() };
        registry.validate()?;
        Ok(registry)
    }

    fn rename(&mut self, part: &Definition, old: &str, new: &str) -> Result<()> {
        if !identifier(old) || !identifier(new) {
            return Err("only source bindings can be renamed".into());
        }
        if self.owner != part.name && self.owner == old && part.name == new {
            self.owner.clone_from(&part.name);
            return Ok(());
        }
        if self.owner != part.name || old == new || part.items.iter().any(|i| i.name == old) || self.id(new).is_some() {
            return Err("conflicting feature or part rename".into());
        }
        let item = part.items.iter().find(|i| i.name == new).ok_or("missing rename target")?;
        let id = self.id(old).ok_or("unknown feature to rename")?;
        if item.kind != Kind::Feature || self.retired.get(new).is_some_and(|owner| *owner != id) {
            return Err("rename target is not a feature or belonged to another feature".into());
        }
        if let Some(seed) = self.rows.iter_mut().find(|r| r.operation == SEED && r.binding() == old) {
            seed.name = seed_name(new);
        }
        let row = self.rows.iter_mut().find(|r| r.name == old).ok_or("unknown feature to rename")?;
        self.retired.remove(new);
        self.retired.insert(std::mem::replace(&mut row.name, new.to_owned()), id);
        Ok(())
    }

    /// Match by name in this definition, in any timeline order. A deletion
    /// retires both its spelling and ID. Never guess renames by position.
    pub(crate) fn plan(input: &Input<'_>, previous: Option<&[u8]>, rename: Option<(&str, &str)>) -> Result<Self> {
        let part = input.part()?;
        let source = digest(input.text.as_bytes());
        let mut registry = match previous {
            Some(bytes) => Self::decode(bytes)?,
            None => Self { owner: part.name.clone(), source: String::new(), rows: vec![], retired: BTreeMap::new() },
        };
        if let Some((old, new)) = rename {
            registry.rename(part, old, new)?;
        }
        if registry.owner != part.name {
            return Err(format!("registry belongs to part '{}'. Use an explicit part rename", registry.owner));
        }
        let mut seen = HashSet::new();
        let previous_count = registry.rows.len();
        for item in &part.items {
            if registry.retired.contains_key(&item.name) {
                return Err(format!("'{}' is retired. Choose a fresh name", item.name));
            }
            let existing = registry.rows.iter().find(|r| !r.name.is_empty() && r.name == item.name);
            if item.kind != Kind::Feature {
                if existing.is_some() {
                    return Err(format!("'{}' was a feature. Choose a fresh name", item.name));
                }
                continue;
            }
            let op = operation(input, item)?;
            seen.insert(item.name.as_str());
            if let Some(row) = existing {
                if row.operation != op {
                    return Err(format!(
                        "'{}' changed operation. Retire the old feature before creating a replacement under another name",
                        item.name
                    ));
                }
            } else {
                if op == LINEAR_HOLE {
                    registry.rows.push(Row { name: seed_name(&item.name), operation: SEED.into(), dimensions: None });
                }
                registry.rows.push(Row { name: item.name.clone(), operation: op, dimensions: None });
            }
        }
        let added = registry.rows.len() != previous_count;
        let removed = registry.rows.iter().any(|r| !r.name.is_empty() && !seen.contains(r.binding()));
        if added || removed {
            if registry.source == source {
                return Err("feature registry does not match the unchanged source".into());
            }
            if rename.is_some() {
                return Err("a rename cannot also create or remove a feature".into());
            }
        }
        for (index, row) in registry.rows.iter_mut().enumerate() {
            if !row.name.is_empty() && !seen.contains(row.binding()) {
                if added {
                    return Err(format!(
                        "ambiguous removal of '{}'. Use an explicit rename or separate removal and addition into two revisions",
                        row.binding()
                    ));
                }
                let name = std::mem::take(&mut row.name);
                if row.operation != SEED {
                    registry.retired.insert(name, index as u64 + 1);
                }
            }
        }
        registry.source = source;
        registry.validate()?;
        Ok(registry)
    }

    /// Allocate the proper feature number at construction time, before native
    /// face names, picks and history are created. Session guards issued IDs
    /// across undo. A descending step starts a fresh, private replay session.
    pub(crate) fn prepare(&self, session: &mut Session, name: &str) -> Result<()> {
        let id = self.id(name).ok_or("missing planned feature")?;
        if session.doc.feature(id).is_some() {
            return Err(format!("feature ID {id} already in use"));
        }
        if session.doc.next_id > id {
            let mut doc = session.doc.as_ref().clone();
            doc.next_id = id;
            *session = Session::new(doc);
        } else if session.doc.next_id != id {
            session.doc_mut().next_id = id;
        }
        Ok(())
    }

    /// Preserve input names across insertion and reordering too. The subset
    /// only admits authored param/let references, never generated dN links.
    /// All generated names are reassigned together before a cold rebuild.
    pub(crate) fn finish(&mut self, session: &mut Session) -> Result<()> {
        let next = self.rows.len() as u64 + 1;
        if session.doc.next_id > next || session.doc.features.len() != self.rows.iter().filter(|r| !r.name.is_empty()).count() {
            return Err("unexpected native feature allocation".into());
        }
        let mut used: HashSet<u64> = self.rows.iter().flat_map(|r| r.dimensions.iter().flatten().copied()).collect();
        for p in &session.doc.params {
            if let Some(n) = p.name.strip_prefix('d').and_then(|s| s.parse::<u64>().ok())
                && format!("d{n}") == p.name
                && !used.insert(n)
            {
                return Err(format!("'{}' is reserved by a model dimension", p.name));
            }
        }
        let mut seen = HashSet::new();
        let mut changes = Vec::new();
        let mut candidate = 1;
        for feature in &session.doc.features {
            let id = feature.id;
            let index = usize::try_from(id).ok().and_then(|i| i.checked_sub(1)).ok_or("invalid feature ID")?;
            let row = self.rows.get_mut(index).ok_or("unplanned feature ID")?;
            let base = valid_digest(&row.operation);
            let expected = if base { "Frozen Base" } else { &row.name };
            if !seen.insert(id) || row.name.is_empty() || feature.name != expected || base != matches!(feature.kind, FeatureKind::Import { .. }) {
                return Err(format!("native feature F{id} does not match the planned binding"));
            }
            if row.operation == SEED && !matches!(feature.kind, FeatureKind::Hole { .. }) {
                return Err(format!("native feature F{id} is not the planned hole seed"));
            }
            if row.operation == LINEAR_HOLE
                && !matches!(&feature.kind, FeatureKind::Pattern { features, pattern: PatternKind::Rectangular { .. }, .. }
                    if matches!(features.as_slice(), [seed] if seed.0.checked_add(1) == Some(id)))
            {
                return Err(format!("native pattern F{id} does not reference its planned hole seed"));
            }
            let count = feature.param_names.len();
            let dimensions = row.dimensions.get_or_insert_with(|| {
                (0..count)
                    .map(|_| {
                        while !used.insert(candidate) {
                            candidate += 1;
                        }
                        candidate
                    })
                    .collect()
            });
            if dimensions.len() != count {
                return Err(format!("'{}' changed model dimension slots", row.name));
            }
            let names: Vec<_> = dimensions.iter().map(|n| format!("d{n}")).collect();
            if feature.param_names != names {
                changes.push((id, names));
            }
        }
        let changed = !changes.is_empty();
        for (id, names) in changes {
            session.doc_mut().feature_mut(id).ok_or("missing native feature")?.param_names = names;
        }
        // Undo temporary allocations after out-of-order replay. Deleted IDs
        // stay reserved even if the native editor appends a new feature.
        if session.doc.next_id != next {
            session.doc_mut().next_id = next;
        }
        if changed {
            session.refresh();
            if let Some(reason) = session.model.results.iter().find_map(|r| r.error.as_ref().or(r.warning.as_ref())) {
                return Err(format!("native rebuild after dimension mapping: {reason}"));
            }
        }
        self.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: &str = "stock = box(10mm, 10mm, 10mm)";
    const TOP: &str = "top = solid.offset_face([stock.top], 2mm)";
    const SIDE: &str = "side = solid.offset_face([stock.right], 1mm)";
    const PORTS: &str = "ports = hole(stock.top, at: linear(count: 2, pitch: 4mm, center: [0mm, 0mm]), d: 1mm)";

    fn part(features: &[&str]) -> String {
        format!("solidscript 1\npart Plate {{\n{}\n}}\n", features.join("\n"))
    }

    fn plan(source: &str, previous: Option<&[u8]>, rename: Option<(&str, &str)>) -> Result<Registry> {
        Registry::plan(&Input::new(source)?, previous, rename)
    }

    #[test]
    fn feature_identity_survives_a_driver_edit_or_explicit_rename() {
        let source = part(&[BLOCK, TOP]);
        let original = plan(&source, None, None).unwrap().encode().unwrap();
        let changed = source.replace("box(", "solid.box(").replace("10mm", "12mm");
        let resized = plan(&changed, Some(&original), None).unwrap();
        assert_eq!(resized.id("stock"), Some(1));
        assert_eq!(resized.id("top"), Some(2));
        assert_eq!(resized.source_digest(), digest(changed.as_bytes()));
        let renamed = changed.replace("stock", "plate");
        assert!(plan(&renamed, Some(&original), None).is_err());
        let named = plan(&renamed, Some(&original), Some(("stock", "plate"))).unwrap();
        assert_eq!(named.id("plate"), Some(1));
        assert_eq!(named.id("stock"), None);
        let saved = named.encode().unwrap();
        assert!(plan(&renamed.replace("Plate", "Bracket"), Some(&saved), None).is_err());
        let moved = plan(&renamed.replace("Plate", "Bracket"), Some(&saved), Some(("Plate", "Bracket"))).unwrap();
        assert_eq!(moved.id("plate"), Some(1));
        let restored = plan(&changed, Some(&saved), Some(("plate", "stock"))).unwrap();
        assert_eq!(restored.id("stock"), Some(1));
        assert_eq!(restored.id("plate"), None);
        assert!(plan(&changed, Some(&saved), None).is_err());
        let stolen = renamed.replace("top =", "stock =");
        assert!(plan(&stolen, Some(&saved), Some(("top", "stock"))).is_err());
        assert!(plan(&renamed, Some(&saved), Some(("plate", "top"))).is_err());
    }

    #[test]
    fn deletion_reserves_names_and_ids() {
        let baseline = plan(&part(&[BLOCK, TOP, SIDE]), None, None).unwrap().encode().unwrap();
        let removed = plan(&part(&[BLOCK, SIDE]), Some(&baseline), None).unwrap().encode().unwrap();
        assert!(plan(&part(&[BLOCK, SIDE, TOP]), Some(&removed), None).is_err());
        assert!(plan(&part(&[BLOCK, "let top = 5mm"]), Some(&removed), None).is_err());
        let replacement = part(&[BLOCK, &TOP.replacen("top", "higher", 1), SIDE]);
        let mixed = part(&[BLOCK, &TOP.replacen("top", "higher", 1)]);
        assert!(plan(&mixed, Some(&baseline), Some(("top", "higher"))).is_err());
        assert!(plan(&replacement, Some(&baseline), None).is_err());
        let registry = plan(&replacement, Some(&removed), None).unwrap();
        assert_eq!(registry.id("higher"), Some(4));
        assert_eq!(registry.id("side"), Some(3));
        assert_eq!(registry.id("top"), None);
    }

    #[test]
    fn linear_hole_and_seed_keep_both_ids_through_rename_reversal_and_reorder() {
        let rail = include_str!("../../../docs/solidscript/examples/rail.solid");
        let initial = plan(rail, None, None).unwrap();
        assert_eq!(initial.id("ports::seed"), Some(2));
        assert_eq!(initial.id("ports"), Some(3));

        let source = part(&[BLOCK, PORTS, SIDE]);
        let mut original = plan(&source, None, None).unwrap();
        original.rows[1].dimensions = Some(vec![2, 3]);
        original.rows[2].dimensions = Some(vec![4]);
        let saved = original.encode().unwrap();
        let edited = PORTS.replace("hole(", "solid.hole(").replace("count: 2", "count: 1").replace("ports", "bores");
        let renamed = part(&[BLOCK, SIDE, &edited]);
        assert!(plan(&renamed, Some(&saved), None).is_err());
        assert!(plan(&renamed, Some(&saved), Some(("ports::seed", "bores"))).is_err());
        let moved = plan(&renamed, Some(&saved), Some(("ports", "bores"))).unwrap();
        assert_eq!(moved.id("bores::seed"), Some(2));
        assert_eq!(moved.id("bores"), Some(3));
        assert_eq!(moved.id("side"), Some(4));
        assert_eq!(moved.id("ports::seed"), None);
        assert_eq!(moved.id("ports"), None);
        let moved = moved.encode().unwrap();
        let restored = plan(&source, Some(&moved), Some(("bores", "ports"))).unwrap();
        assert_eq!(restored.rows, original.rows);
        let deleted = plan(&part(&[BLOCK, SIDE]), Some(&moved), None).unwrap().encode().unwrap();
        assert!(plan(&source, Some(&deleted), None).is_err());
        assert!(plan(&renamed, Some(&deleted), None).is_err());
        let fresh = plan(&source.replace("ports", "holes"), Some(&deleted), None).unwrap();
        assert_eq!(fresh.id("holes::seed"), Some(5));
        assert_eq!(fresh.id("holes"), Some(6));
    }

    #[test]
    fn reject_detached_generated_names_and_non_linear_holes() {
        let source = part(&[BLOCK, PORTS]);
        assert!(plan(&source.replace("linear(", "circular("), None, None).is_err());
        let registry = plan(&source, None, None).unwrap();
        let mut wrong = registry.clone();
        wrong.rows[1].name = seed_name("other");
        assert!(wrong.encode().is_err());
        let mut retired = registry.clone();
        retired.retired.insert("former".into(), 2);
        assert!(retired.encode().is_err());
        for index in [1, 2] {
            let mut orphan = registry.clone();
            orphan.rows.remove(index);
            assert!(orphan.encode().is_err());
        }
    }

    #[test]
    fn incompatible_operation_or_base_cannot_keep_a_face_identity() {
        let hole = "bore = solid.cylinder(3mm, 12mm, [0mm, 0mm, -1mm], \"cut\")";
        let saved = plan(&part(&[BLOCK, hole]), None, None).unwrap().encode().unwrap();
        assert!(plan(&part(&[BLOCK, &hole.replace("cut", "join")]), Some(&saved), None).is_err());
        assert!(plan(&part(&[BLOCK, "bore = face.delete([stock.right])"]), Some(&saved), None).is_err());
        let base = |tag| format!("stock = base(\"{}\")", digest(tag));
        let frozen = plan(&part(&[&base(b"original")]), None, None).unwrap().encode().unwrap();
        assert!(plan(&part(&[&base(b"different")]), Some(&frozen), None).is_err());
        let tracked = plan(&part(&[&base(b"original"), TOP]), Some(&frozen), None).unwrap();
        assert_eq!(tracked.id("stock"), Some(1));
        assert_eq!(tracked.id("top"), Some(2));
    }

    #[test]
    fn reject_invalid_history_even_with_a_valid_checksum() {
        let registry = plan(&part(&[BLOCK, TOP]), None, None).unwrap();
        let mut bytes = registry.encode().unwrap();
        assert_eq!(Registry::decode(&bytes).unwrap(), registry);
        bytes.pop();
        assert!(Registry::decode(&bytes).is_err());
        assert!(Registry::decode(&vec![0; MAX_BYTES + 1]).is_err());
        let mut missing = registry.clone();
        missing.rows.pop();
        assert!(plan(&part(&[BLOCK, TOP]), Some(&missing.encode().unwrap()), None).is_err());
        for aliases in [r#"[["old",0]]"#, r#"[["old",3]]"#, r#"[["stock",1]]"#, r#"[["old",1],["old",2]]"#] {
            let body = format!(r#"["Plate","{}",[["stock","solid.box",[]],["top","solid.offset_face",[]]],{}]"#, registry.source, aliases);
            let encoded = format!("{VERSION} {}\n{body}", digest(body.as_bytes()));
            assert!(Registry::decode(encoded.as_bytes()).is_err(), "{aliases}");
        }
        for rows in [
            r#"[["stock","solid.box",[1]],["stock","face.delete",[]]]"#,
            r#"[["stock","solid.box",[1]],["top","solid.offset_face",[1]]]"#,
            r#"[["stock","solid.box",[0]]]"#,
            r#"[["stock","solid.box",[]],["","face.delete",[]]]"#,
            r#"[["../stock","solid.box",[]]]"#,
            r#"[["stock","face.delete",[]]]"#,
        ] {
            let body = format!(r#"["Plate","{}",{},[]]"#, registry.source, rows);
            let encoded = format!("{VERSION} {}\n{body}", digest(body.as_bytes()));
            assert!(Registry::decode(encoded.as_bytes()).is_err(), "{rows}");
        }
    }

    // Native tests exercise the actual command allocator and a cold file read.
    #[test]
    fn native_reorder_and_delete_preserve_dimensions_and_high_water_mark() {
        let build = |features: &[&str], previous: Option<&[u8]>| {
            let source = part(features);
            let input = Input::new(&source).unwrap();
            let mut registry = Registry::plan(&input, previous, None).unwrap();
            let session = input.run(None, &mut registry).unwrap();
            let bytes = crate::snapshot::encode(&session).unwrap();
            (solidcraft_io::read_design(&bytes).unwrap(), registry.encode().unwrap())
        };
        let (original, ids) = build(&[BLOCK, TOP, SIDE], None);
        assert!(original.params.is_empty());
        assert!(!original.feature(2).unwrap().param_names.is_empty());
        let (reordered, ids) = build(&[BLOCK, SIDE, TOP], Some(&ids));
        assert_eq!(reordered.features.iter().map(|f| f.id).collect::<Vec<_>>(), [1, 3, 2]);
        assert_eq!(reordered.next_id, 4);
        for old in &original.features {
            let new = reordered.feature(old.id).unwrap();
            assert_eq!(old.name, new.name);
            assert_eq!(old.param_names, new.param_names);
        }
        let (trimmed, ids) = build(&[BLOCK, TOP], Some(&ids));
        assert_eq!(trimmed.next_id, 4);
        let (replaced, _) = build(&[BLOCK, TOP, &SIDE.replacen("side", "wider", 1)], Some(&ids));
        assert_eq!(replaced.feature(4).unwrap().name, "wider");
        assert_ne!(replaced.feature(4).unwrap().param_names, original.feature(3).unwrap().param_names);

        let dimension = &original.feature(3).unwrap().param_names[0];
        let source = part(&[&format!("param {dimension} = 2mm"), BLOCK, TOP]);
        let input = Input::new(&source).unwrap();
        let mut registry = Registry::plan(&input, Some(&ids), None).unwrap();
        assert!(input.run(None, &mut registry).is_err());
    }
}
