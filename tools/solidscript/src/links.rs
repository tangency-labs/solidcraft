//! Project links in an explicit set of named source snapshots. No filesystem access.
use crate::{DefinitionKind, Dialect, ExprKind, Kind, parse_file};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// A resolved `use`. Each span refers to the original UTF-8 bytes of `file`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub file: String,
    pub owner: String,
    pub alias: String,
    pub target_file: String,
    pub target: String,
    pub kind: DefinitionKind,
    pub span: Range<usize>,
    /// Exact identifier after `definition:`, if present.
    pub definition_span: Option<Range<usize>>,
}

/// A literal imported by a source file. Its path names a supplied asset, never a host path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetLink {
    pub file: String,
    pub target_file: String,
    /// The local use alias if this is an assembly or part instance.
    pub alias: Option<String>,
    pub operation: String,
    pub span: Range<usize>,
}

/// Project links in source order. Use `affected` to review incoming links before a rename.
#[derive(Debug)]
pub struct Graph {
    pub links: Vec<Link>,
    pub assets: Vec<AssetLink>,
    definitions: HashMap<String, HashMap<String, usize>>,
    incoming: Vec<Vec<(usize, Option<usize>)>>,
}

impl Graph {
    /// Guard an unattended reload. New aliases are fine. Removing an existing
    /// link or changing its target requires review, including an implicit selector
    /// whose file now contains a different definition. The explicit project rename
    /// operation can instead check the declared change. A name alone cannot detect
    /// a replacement under an identical file, definition, and kind.
    pub fn check_bindings(&self, updated: &Graph) -> Result<(), String> {
        // Asset aliases can move relative to each other. The remaining import
        // statements have no alias, so keep their original per-file order.
        let mut named = HashMap::new();
        let mut unnamed = HashMap::new();
        for new in updated.assets.iter().rev() {
            match &new.alias {
                Some(alias) => {
                    named.insert((&new.file, alias), new);
                }
                None => unnamed.entry(&new.file).or_insert_with(Vec::new).push(new),
            }
        }
        for old in &self.assets {
            let new = match &old.alias {
                Some(alias) => named.remove(&(&old.file, alias)),
                None => unnamed.get_mut(&old.file).and_then(Vec::pop),
            }
            .ok_or_else(|| format!("{}: missing previous asset {}", old.file, old.target_file))?;
            if old.operation != new.operation || old.target_file != new.target_file {
                return Err(format!("{}: asset reference changed from {} to {}", old.file, old.target_file, new.target_file));
            }
        }
        let mut targets = HashMap::new();
        for link in &updated.links {
            targets.insert((&link.file, &link.owner, &link.alias), link);
        }
        for old in &self.links {
            let key = (&old.file, &old.owner, &old.alias);
            let Some(new) = targets.get(&key) else {
                return Err(format!("missing previous link {}#{}.{}", old.file, old.owner, old.alias));
            };
            if old.target_file != new.target_file || old.target != new.target || old.kind != new.kind {
                return Err(format!(
                    "{}#{}.{} changed target from {:?} {}#{} to {:?} {}#{}. Review before rebinding",
                    old.file, old.owner, old.alias, old.kind, old.target_file, old.target, new.kind, new.target_file, new.target
                ));
            }
        }
        Ok(())
    }

    /// Include every direct or transitive importer. Even when a link has no
    /// explicit selector, an occurrence in a different file can reference it.
    pub fn affected(&self, file: &str, definition: &str) -> Result<Vec<&Link>, String> {
        let start =
            self.definitions.get(file).and_then(|defs| defs.get(definition)).ok_or_else(|| format!("unknown definition {file}#{definition}"))?;
        let mut pending = vec![*start];
        let mut visited = HashSet::new();
        let mut affected = Vec::new();
        while let Some(target) = pending.pop() {
            if !visited.insert(target) {
                continue;
            }
            for &(owner, link) in self.incoming.get(target).ok_or("invalid definition index")? {
                if let Some(index) = link {
                    affected.push(index);
                }
                pending.push(owner);
            }
        }
        affected.sort_unstable();
        affected.into_iter().map(|index| self.links.get(index).ok_or_else(|| "invalid link index".to_string())).collect()
    }
}

/// Analyze a complete project snapshot. Paths are canonical project-relative
/// names, with forward slashes. Sources are never read from the host.
pub fn analyze(files: &[(&str, &str)]) -> Result<Graph, String> {
    analyze_impl(files, None)
}

/// Resolve a complete in-memory source package. Check every literal import against
/// its supplied asset or source path without opening anything on the host.
pub fn analyze_project(files: &[(&str, &str)], assets: &[&str]) -> Result<Graph, String> {
    analyze_impl(files, Some(assets))
}

fn analyze_impl(files: &[(&str, &str)], assets: Option<&[&str]>) -> Result<Graph, String> {
    if files.is_empty() || files.len() > 256 {
        return Err("expected 1 to 256 named sources".into());
    }
    let mut remaining = 4 * crate::MAX_BYTES;
    let mut paths = HashMap::new();
    let mut parsed = Vec::with_capacity(files.len());
    let listed = assets.unwrap_or_default();
    if listed.len() > 16384 {
        return Err("too many project assets".into());
    }
    let mut path_budget = 8 * crate::MAX_BYTES;
    for path in files.iter().map(|&(path, _)| path).chain(listed.iter().copied()) {
        path_budget = path_budget.checked_sub(path.len()).ok_or("project paths exceed 8 MiB")?;
        if resolve("", path)? != path {
            return Err(format!("expected a canonical project path, found {path}"));
        }
        // Reject case collisions at directory boundaries too. A file cannot
        // be a parent of another source in a project published as a directory.
        for (end, _) in path.match_indices('/') {
            let dir = path.get(..end).ok_or("invalid project path")?;
            if let Some(previous) = paths.insert(dir.to_lowercase(), Some(dir))
                && previous != Some(dir)
            {
                return Err(format!("ambiguous project directory {dir}"));
            }
        }
        if paths.insert(path.to_lowercase(), None).is_some() {
            return Err(format!("duplicate or case-ambiguous project path {path}"));
        }
    }
    let mut unused = HashSet::new();
    for &name in listed {
        if !asset(name) {
            return Err(format!("unsupported asset type {name}"));
        }
        unused.insert(name);
    }
    let present = unused.clone();
    for &(path, source) in files {
        if assets.is_some() && asset(path) {
            return Err(format!("source has an asset extension: {path}"));
        }
        remaining = remaining.checked_sub(source.len()).ok_or("project source exceeds 4 MiB")?;
        let file = parse_file(source).map_err(|e| format!("{path}: {e}"))?;
        if file.has_stubs() {
            return Err(format!("{path}: unsupported definitions may hide links"));
        }
        parsed.push((path, source, file));
    }
    let mut graph = Graph { links: Vec::new(), assets: Vec::new(), definitions: HashMap::new(), incoming: Vec::new() };
    let mut catalog = Catalog::default();
    for (path, _, file) in &parsed {
        let mut names = HashMap::new();
        for def in &file.definitions {
            let id = catalog.entries.len();
            if id >= 16384 {
                return Err("too many project definitions".into());
            }
            let params =
                def.items.iter().filter(|item| item.kind == Kind::Param).enumerate().map(|(position, item)| (item.name.as_str(), position)).collect();
            names.insert(def.name.clone(), id);
            if let Some(kind) = constructor(def.kind) {
                // More than one candidate of the requested type needs a selector.
                catalog.by_kind.entry((*path, kind)).and_modify(|v| *v = None).or_insert(Some(id));
            }
            catalog.entries.push(Entry { path, def, params });
            graph.incoming.push(Vec::new());
        }
        graph.definitions.insert((*path).to_owned(), names);
    }

    // Bound repeated names as well as source bytes. A single long target name can
    // otherwise be copied thousands of times by short, implicit selectors.
    let mut link_bytes = 8 * crate::MAX_BYTES;
    let mut mesh_units = HashMap::new();
    for (path, source, file) in &parsed {
        let names = graph.definitions.get(*path).ok_or("missing file")?;
        let mut expressions = file.expressions.iter().peekable();
        for def in &file.definitions {
            let owner = *names.get(&def.name).ok_or("missing definition")?;
            let mut asset_calls = HashSet::new();
            if assets.is_some() && file.dialect == Dialect::Partdown3 {
                let mut aliases = HashMap::new();
                let mut calls = HashMap::new();
                for item in def.items.iter().filter(|item| item.kind == Kind::Use) {
                    if let [id] = item.values.as_slice() {
                        calls.insert(*id, &item.name);
                        if let ExprKind::Call { callee, .. } = file.expressions[*id].kind
                            && crate::syntax::spelling(source, file, callee) == "part"
                        {
                            aliases.insert(item.name.as_str(), item.span.end);
                        }
                    }
                }
                // A Partdown source has exactly one top-level definition. Scan nested calls
                // too, including replacements inside an imported assembly and sketch artwork.
                for (id, expr) in file.expressions.iter().enumerate() {
                    let ExprKind::Call { callee, args } = &expr.kind else { continue };
                    let text = |i| crate::syntax::spelling(source, file, i);
                    let op = text(*callee);
                    let Some(value) = import_target(op, args) else {
                        if matches!(op, "part" | "assembly" | "import") {
                            return Err(format!("{path}: expected an import target"));
                        }
                        continue;
                    };
                    let Some(relative) = text(value).strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
                        if !matches!(op, "import" | "cut" | "stock") || !matches!(file.expressions[value].kind, ExprKind::Name) {
                            return Err(format!("{path}: expected a literal path or import alias"));
                        }
                        if !aliases.get(text(value)).is_some_and(|&end| end <= expr.span.start) {
                            return Err(format!("{path}: expected a previously declared part alias, found {}", text(value)));
                        }
                        continue;
                    };
                    let resolved = resolve(path, relative)?;
                    link_bytes = link_bytes.checked_sub(path.len() + resolved.len()).ok_or("project link names exceed 8 MiB")?;
                    if asset(&resolved) {
                        if !present.contains(resolved.as_str()) {
                            return Err(format!("{path}: missing project asset {resolved}"));
                        }
                        if op != "import" && matches!(extension(&resolved).as_str(), "svg" | "dxf") {
                            return Err(format!("{path}: use import() for sketch artwork"));
                        }
                        if extension(&resolved) == "stl" {
                            let unit = crate::syntax::named(args, "unit").map(text);
                            if let Some(old) = mesh_units.insert(resolved.clone(), unit)
                                && old != unit
                            {
                                return Err(format!("{path}: inconsistent mesh units for {resolved}"));
                            }
                        }
                        unused.remove(resolved.as_str());
                        asset_calls.insert(id);
                        graph.assets.push(AssetLink {
                            file: (*path).to_owned(),
                            target_file: resolved,
                            alias: calls.get(&id).copied().cloned(),
                            operation: op.to_owned(),
                            span: file.expressions[value].span.clone(),
                        });
                    } else {
                        let expected = if op == "assembly" { "assembly" } else { "part" };
                        let target = catalog
                            .by_kind
                            .get(&(resolved.as_str(), expected))
                            .and_then(|entry| *entry)
                            .ok_or_else(|| format!("{path}: missing or ambiguous {expected} source {resolved}"))?;
                        // The ordinary use loop below also adds its alias for refactors.
                        graph.incoming.get_mut(target).ok_or("invalid import")?.push((owner, None));
                    }
                }
            }
            // A file can export Assembly() which in turn constructs a local Part()
            // that uses an external sketch. Carry dependencies through these calls.
            while let Some(expr) = expressions.next_if(|expr| expr.span.start < def.span.end) {
                if file.dialect == Dialect::SolidScript1
                    && let ExprKind::Call { callee, .. } = expr.kind
                    && let Some(name) = file.expressions.get(callee)
                    && name.kind == ExprKind::Name
                    && let Some(target) = source.get(name.span.clone()).and_then(|s| names.get(s))
                {
                    graph.incoming.get_mut(*target).ok_or("invalid constructor")?.push((owner, None));
                }
            }
            // Only part and assembly blocks can contain a use statement.
            for item in def.items.iter().filter(|item| item.kind == Kind::Use) {
                if item.values.first().is_some_and(|id| asset_calls.contains(id)) {
                    continue;
                }
                if graph.links.len() >= 16384 {
                    return Err("too many project links".into());
                }
                let (target, definition_span) = catalog
                    .target(&graph, path, source, file, item)
                    .map_err(|why| format!("{path}#{}.{} at byte {}: {why}", def.name, item.name, item.span.start))?;
                let entry = catalog.entries.get(target).ok_or("invalid target")?;
                let bytes = path.len() + def.name.len() + item.name.len() + entry.path.len() + entry.def.name.len();
                link_bytes = link_bytes.checked_sub(bytes).ok_or("project link names exceed 8 MiB")?;
                graph.incoming.get_mut(target).ok_or("invalid target")?.push((owner, Some(graph.links.len())));
                graph.links.push(Link {
                    file: (*path).to_owned(),
                    owner: def.name.clone(),
                    alias: item.name.clone(),
                    target_file: entry.path.to_owned(),
                    target: entry.def.name.clone(),
                    kind: entry.def.kind,
                    span: item.span.clone(),
                    definition_span,
                });
            }
        }
    }
    if let Some(name) = unused.iter().min() {
        return Err(format!("unreferenced project asset {name}"));
    }
    catalog.check_cycles(&graph)?;
    Ok(graph)
}

fn extension(path: &str) -> String {
    path.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default()
}

fn asset(path: &str) -> bool {
    matches!(extension(path).as_str(), "step" | "stp" | "stl" | "svg" | "dxf")
}

fn constructor(kind: DefinitionKind) -> Option<&'static str> {
    match kind {
        DefinitionKind::Part => Some("part"),
        DefinitionKind::Assembly => Some("assembly"),
        DefinitionKind::Sketch => Some("sketch"),
        _ => None,
    }
}

struct Entry<'a> {
    path: &'a str,
    def: &'a crate::Definition,
    params: HashMap<&'a str, usize>,
}

#[derive(Default)]
struct Catalog<'a> {
    entries: Vec<Entry<'a>>,
    by_kind: HashMap<(&'a str, &'static str), Option<usize>>,
}

impl Catalog<'_> {
    fn target(
        &self,
        graph: &Graph,
        path: &str,
        source: &str,
        file: &crate::SourceFile,
        item: &crate::Item,
    ) -> Result<(usize, Option<Range<usize>>), String> {
        let expr = |id: usize| file.expressions.get(id).ok_or("invalid link expression");
        let text = |id| source.get(expr(id)?.span.clone()).ok_or("invalid link span");
        let [root] = item.values.as_slice() else { return Err("expected one link".into()) };
        let ExprKind::Call { callee, args } = &expr(*root)?.kind else { return Err("expected a constructor".into()) };
        let [first, overrides @ ..] = args.as_slice() else { return Err("missing path".into()) };
        let kind = text(*callee)?;
        let relative = text(first.value)?.strip_prefix('"').and_then(|s| s.strip_suffix('"')).ok_or("expected a quoted path")?;
        let name = resolve(path, relative)?;
        let defs = graph.definitions.get(&name).ok_or_else(|| format!("missing project source {name}"))?;
        let (target, selector) = if let Some(arg) = overrides.iter().find(|a| a.label.as_deref() == Some("definition")) {
            let selection = expr(arg.value)?;
            if selection.kind != ExprKind::Name {
                return Err("definition must be a single name".into());
            }
            let requested = text(arg.value)?;
            let id = defs.get(requested).ok_or_else(|| format!("missing definition {name}#{requested}"))?;
            (*id, Some(selection.span.clone()))
        } else {
            match self.by_kind.get(&(name.as_str(), kind)) {
                Some(Some(id)) => (*id, None),
                Some(None) => return Err(format!("ambiguous {kind} in {name}, select one with definition: Name")),
                None => return Err(format!("no {kind} in {name}")),
            }
        };
        let entry = self.entries.get(target).ok_or("missing linked definition")?;
        if constructor(entry.def.kind) != Some(kind) {
            return Err(format!("expected {kind}, found {:?} at {name}#{}", entry.def.kind, entry.def.name));
        }
        let mut positional = 0;
        for arg in overrides {
            match arg.label.as_deref() {
                Some("definition") => {}
                Some("copies" | "mirror" | "material") if file.dialect == Dialect::Partdown3 => {}
                None => {
                    positional += 1;
                    if positional > entry.params.len() {
                        return Err(format!("too many positional overrides for {name}#{}", entry.def.name));
                    }
                }
                Some(label) => {
                    let position = entry.params.get(label).ok_or_else(|| format!("unknown input {name}#{}.{label}", entry.def.name))?;
                    if *position < positional {
                        return Err(format!("input {label} already given by position"));
                    }
                }
            }
        }
        Ok((target, selector))
    }

    // Traverse importers without recursive calls. Reverse the back edge witness
    // in the diagnostic so it reads from each importer to its dependency.
    fn check_cycles(&self, graph: &Graph) -> Result<(), String> {
        let mut done = HashSet::new();
        let mut active = HashSet::new();
        let mut stack = Vec::new();
        for start in 0..self.entries.len() {
            if done.contains(&start) {
                continue;
            }
            stack.push((start, 0));
            active.insert(start);
            while let Some((node, cursor)) = stack.last_mut() {
                let edges = graph.incoming.get(*node).ok_or("invalid dependency")?;
                if let Some(&(next, _)) = edges.get(*cursor) {
                    *cursor += 1;
                    if done.contains(&next) {
                        continue;
                    }
                    if !active.insert(next) {
                        let mut cycle = vec![next];
                        for &(index, _) in stack.iter().rev() {
                            cycle.push(index);
                            if index == next {
                                break;
                            }
                        }
                        let names =
                            cycle.iter().filter_map(|&i| self.entries.get(i)).map(|e| format!("{}#{}", e.path, e.def.name)).collect::<Vec<_>>();
                        return Err(format!("dependency cycle: {}", names.join(" -> ")));
                    }
                    stack.push((next, 0));
                } else {
                    active.remove(node);
                    done.insert(*node);
                    stack.pop();
                }
            }
        }
        Ok(())
    }
}

fn import_target(op: &str, args: &[crate::Argument]) -> Option<crate::ExprId> {
    match op {
        "part" | "assembly" | "import" | "stock" => args.first().filter(|a| a.label.is_none()).map(|a| a.value),
        "cut" => crate::syntax::named(args, "import"),
        _ => None,
    }
}

/// Produce a temporary root-relative view of one module for native replay.
/// The original bytes, and any spans in them, remain authoritative for edits.
/// Call analyze_project first to verify existence, type, aliases and cycles.
pub fn canonicalize_imports(importer: &str, source: &str) -> Result<String, String> {
    if resolve_from("", importer)? != importer {
        return Err("expected a canonical module name".into());
    }
    let file = parse_file(source).map_err(|e| e.to_string())?;
    if file.dialect != Dialect::Partdown3 {
        return Err("expected a Partdown 3 module".into());
    }
    let mut patches = Vec::new();
    let mut total = source.len();
    for expr in &file.expressions {
        let ExprKind::Call { callee, args } = &expr.kind else { continue };
        let op = crate::syntax::spelling(source, &file, *callee);
        let Some(value) = import_target(op, args) else { continue };
        let node = file.expressions.get(value).ok_or("invalid import target")?;
        if node.kind != ExprKind::String {
            continue;
        }
        let span = node.span.start + 1..node.span.end - 1;
        let original = source.get(span.clone()).ok_or("invalid import path span")?;
        let canonical = resolve_from(importer, original)?;
        total = total - span.len() + canonical.len();
        if total > crate::MAX_BYTES {
            return Err("resolved source exceeds 1 MiB".into());
        }
        if canonical != original {
            patches.push((span, canonical));
        }
    }
    // Expression order is postorder, so a nested replacement can precede
    // the enclosing assembly's own path. Apply patches in source order.
    patches.sort_unstable_by_key(|(span, _)| span.start);
    let mut output = String::with_capacity(total);
    let mut previous = 0;
    for (span, name) in patches {
        output.push_str(source.get(previous..span.start).ok_or("overlapping import paths")?);
        output.push_str(&name);
        previous = span.end;
    }
    output.push_str(source.get(previous..).ok_or("invalid import path")?);
    Ok(output)
}

/// Resolve a literal relative to a canonical module name, never the host.
pub fn resolve(importer: &str, path: &str) -> Result<String, String> {
    if !importer.is_empty() && resolve_from("", importer)? != importer {
        return Err("expected a canonical importer name".into());
    }
    resolve_from(importer, path)
}

fn resolve_from(importer: &str, path: &str) -> Result<String, String> {
    if path.is_empty() || path.len() > 1024 || path.split('/').count() > 64 || path.chars().any(|c| c.is_control() || "\\:\"<>|*?#".contains(c)) {
        return Err("invalid project path".into());
    }
    let mut components = importer.split('/').collect::<Vec<_>>();
    components.pop();
    for part in path.split('/') {
        match part {
            "" => return Err("absolute path or empty path component".into()),
            "." => {}
            ".." => {
                components.pop().ok_or("path escapes the project")?;
            }
            _ => components.push(part),
        }
    }
    if matches!(path.rsplit('/').next(), Some("." | "..")) {
        return Err("path must name a source".into());
    }
    if components.len() > 64 {
        return Err("too many path components".into());
    }
    let result = components.join("/");
    if result.len() > 1024 {
        return Err("resolved path exceeds 1024 bytes".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARTS: &str = "solidscript 1\npart Left { param width = 2mm; let rear = 1mm }\npart Right {}\nsketch Outline {}";

    #[test]
    fn resolves_in_the_importers_directory_and_preserves_selector_spans() {
        let machine = concat!(
            "solidscript 1\r\nassembly Machine {\r\n",
            "  // ø and CRLF are preserved\r\n",
            "  use a = part(\"../parts/set.solid\", definition: // choice\r\n    Left, width: 4mm)\r\n",
            "  use b = sketch(\"../parts/./set.solid\")\r\n",
            "}\r\n"
        );
        let graph = analyze(&[("parts/set.solid", PARTS), ("top/m.solid", machine)]).unwrap();
        let [left, outline] = graph.links.as_slice() else { panic!("expected both links") };
        assert_eq!(left.file, "top/m.solid");
        assert_eq!(left.owner, "Machine");
        assert_eq!(left.alias, "a");
        assert_eq!(left.target_file, "parts/set.solid");
        assert_eq!(left.target, "Left");
        assert_eq!(left.kind, DefinitionKind::Part);
        assert_eq!(&machine[left.definition_span.clone().unwrap()], "Left");
        assert!(machine[left.span.clone()].starts_with("use a = part("));
        assert_eq!(outline.target, "Outline");
        assert!(outline.definition_span.is_none());
        assert_eq!(graph.affected("parts/set.solid", "Left").unwrap(), vec![left]);
        assert!(graph.affected("parts/set.solid", "Right").unwrap().is_empty());
        assert!(graph.affected("parts/set.solid", "Missing").is_err());
    }

    #[test]
    fn project_rename_keeps_independent_targets_with_identical_names() {
        let source = concat!(
            "solidscript 1\nassembly Rig {\n",
            "  use a = part(\"a/p.solid\", definition: Left, width: 4mm)\n",
            "  use b = part(\"b/p.solid\", definition: Left, width: 5mm)\n",
            "  require a.width != b.width // width of Left\n}",
        );
        let files = [("a/p.solid", PARTS), ("b/p.solid", PARTS), ("top.solid", source)];
        let renamed = crate::rename::project(&files, "a/p.solid", "Left", "Port").unwrap();
        assert_eq!(renamed, [PARTS.replace("Left", "Port"), PARTS.to_owned(), source.replacen("Left", "Port", 1)]);
        let changed = crate::rename::project(&files, "b/p.solid", "Left.width", "span").unwrap();
        let expected = source.replace("width: 5mm", "span: 5mm").replace("b.width", "b.span");
        assert_eq!(changed, [PARTS.to_owned(), PARTS.replace("width", "span"), expected]);
    }

    #[test]
    fn reverse_edges_follow_local_constructors_and_multiple_occurrences() {
        let sketch = "solidscript 1\nsketch Ring {}";
        let roller = "solidscript 1\npart Sleeve { use ring = sketch(\"ring.solid\") }\nassembly Roller { s = Sleeve() }";
        let conveyor = "solidscript 1\nassembly Conveyor { use a = assembly(\"roller.solid\"); use b = assembly(\"roller.solid\") }";
        let line = "solidscript 1\nassembly Line { use drive = assembly(\"conveyor.solid\") }";
        let graph = analyze(&[("line.solid", line), ("roller.solid", roller), ("conveyor.solid", conveyor), ("ring.solid", sketch)]).unwrap();
        let aliases = |file, def| graph.affected(file, def).unwrap().into_iter().map(|l| l.alias.as_str()).collect::<Vec<_>>();
        assert_eq!(aliases("ring.solid", "Ring"), ["drive", "ring", "a", "b"]);
        assert_eq!(aliases("roller.solid", "Sleeve"), ["drive", "a", "b"]);
        assert_eq!(aliases("conveyor.solid", "Conveyor"), ["drive"]);
    }

    #[test]
    fn never_guesses_the_definition_or_ignores_invalid_overrides() {
        for (call, expected) in [
            ("part(\"set.solid\")", "ambiguous part"),
            ("part(\"set.solid\", definition: Absent)", "missing definition"),
            ("part(\"set.solid\", definition: Left.top)", "single name"),
            ("part(\"set.solid\", definition: Outline)", "expected part"),
            ("assembly(\"set.solid\")", "no assembly"),
            ("part(\"set.solid\", definition: Left, rear: 2mm)", "unknown input"),
            ("part(\"set.solid\", 2mm, definition: Left, width: 3mm)", "already given"),
            ("part(\"set.solid\", 2mm, 4mm, definition: Left)", "too many positional"),
        ] {
            let source = format!("solidscript 1\nassembly Machine {{ use x = {call} }}");
            let error = analyze(&[("machine.solid", &source), ("set.solid", PARTS)]).unwrap_err();
            assert!(error.contains(expected) && error.contains("machine.solid#Machine.x"), "{call}: {error}");
        }
    }

    #[test]
    fn rejects_paths_outside_the_snapshot_and_unsupported_inputs() {
        for path in [
            "../set.solid",
            "/set.solid",
            "C:/set.solid",
            "http://host/set.solid",
            "unlisted.solid",
            "set.solid/.",
            "SET.solid",
            "x//y",
            "part\\\\set.solid",
        ] {
            let source = format!("solidscript 1\nassembly Machine {{ use x = sketch(\"{path}\") }}");
            assert!(analyze(&[("machine.solid", &source), ("set.solid", PARTS)]).is_err(), "{path}");
        }
        for key in ["set.solid", "Set.solid", "a/../set.solid", "./set.solid"] {
            assert!(analyze(&[("set.solid", PARTS), (key, PARTS)]).is_err(), "{key}");
        }
        assert!(analyze(&[("set.solid", "solidscript 1\npart P {}\nstudy S of P {}")]).is_err());
        assert!(analyze(&[("Parts/a.solid", PARTS), ("parts/b.solid", PARTS)]).is_err());
        assert!(analyze(&[("set.solid", PARTS), ("set.solid/b.solid", PARTS)]).is_err());
        assert!(analyze(&[]).is_err());
    }

    #[test]
    fn reload_never_silently_retargets_an_existing_alias() {
        let source = "solidscript 1\nassembly Rig { use side = part(\"p.solid\") }";
        let build = |name: &str, root: &str| {
            let part = format!("solidscript 1\npart {name} {{}}");
            analyze(&[("p.solid", &part), ("top.solid", root)]).unwrap()
        };
        let old = build("Left", source);
        let new = build("Right", source);
        let reason = old.check_bindings(&new).unwrap_err();
        assert!(reason.contains("Rig.side") && reason.contains("p.solid#Left") && reason.contains("p.solid#Right"));
        let explicit = build("Left", &source.replace("p.solid\")", "p.solid\", definition: Left)"));
        old.check_bindings(&explicit).unwrap();
        assert!(old.check_bindings(&build("Left", "solidscript 1\nassembly Rig {}")).is_err());
    }

    #[test]
    fn cycles_include_a_readable_import_chain() {
        let a = "solidscript 1\nassembly A { b = B() }\nassembly B { use c = assembly(\"other.solid\") }";
        let c = "solidscript 1\nassembly C { use a = assembly(\"first.solid\", definition: A) }";
        let error = analyze(&[("first.solid", a), ("other.solid", c)]).unwrap_err();
        assert!(error.contains("first.solid#A -> first.solid#B -> other.solid#C -> first.solid#A"), "{error}");
        let self_link = "solidscript 1\nassembly Loop { use x = assembly(\"loop.solid\") }";
        assert!(analyze(&[("loop.solid", self_link)]).unwrap_err().contains("cycle"));
    }

    #[test]
    fn long_dependency_chains_do_not_use_the_call_stack() {
        use std::fmt::Write;
        let mut chain = String::from("solidscript 1\nassembly A0 {}\n");
        for n in 1..2048 {
            writeln!(&mut chain, "assembly A{n} {{ x = A{}() }}", n - 1).unwrap();
        }
        let root = "solidscript 1\nassembly Root { use end = assembly(\"c.solid\", definition: A2047) }";
        let graph = analyze(&[("c.solid", &chain), ("root.solid", root)]).unwrap();
        assert_eq!(graph.affected("c.solid", "A0").unwrap().len(), 1);
    }

    #[test]
    fn project_checks_assets_inside_sketch_replacement_and_cut() {
        let root = r#"partdown 3
assembly "Fixture" {
    use outer = assembly("assets/frame.STEP", replace: [lid: part("box/top.part")], without: [leg[1]])
    use spare = part("box/top.part", copies: 2, mirror: yz)
}"#;
        let top = r#"partdown 3
part "Lid" {
    sketch plan on xy {
        logo = import("../assets/logo.svg", width: 15 mm)
        trim = import("../assets/edge.dxf")
    }
    body = import("../assets/body.stp")
    tool = cut(import: "../assets/tool.stl")
}"#;
        let files = [("document.part", root), ("box/top.part", top)];
        let assets = ["assets/frame.STEP", "assets/logo.svg", "assets/edge.dxf", "assets/body.stp", "assets/tool.stl"];
        let graph = analyze_project(&files, &assets).unwrap();
        assert_eq!(graph.links.len(), 1);
        assert_eq!(graph.links[0].alias, "spare");
        assert_eq!(graph.assets.len(), assets.len());
        assert_eq!(graph.assets[0].alias.as_deref(), Some("outer"));
        assert_eq!(&root[graph.assets[0].span.clone()], "\"assets/frame.STEP\"");
        assert_eq!(&top[graph.assets[1].span.clone()], "\"../assets/logo.svg\"");
        assert!(analyze_project(&files, &assets[..4]).is_err());
        assert!(analyze_project(&files[..1], &assets[..1]).is_err());
        for extra in ["assets/unused.step", "assets/FRAME.STEP", "ASSETS/spare.stl", "../outside.step", "box/top.part/part.step"] {
            let mut names = assets.to_vec();
            names.push(extra);
            assert!(analyze_project(&files, &names).is_err(), "{extra}");
        }
        let renamed = root.replace("outer", "spare2");
        let changed = analyze_project(&[("document.part", &renamed), files[1]], &assets).unwrap();
        assert!(graph.check_bindings(&changed).is_err());
    }

    #[test]
    fn project_rejects_invalid_asset_identity_and_import_cycles() {
        let part = "partdown 3\npart \"Tray\" { x = import(\"module.part\") }";
        let module = "partdown 3\npart \"Inner\" { y = cut(import:\"document.part\") }";
        let graph = analyze_project(&[("document.part", part), ("module.part", module)], &[]);
        assert!(graph.unwrap_err().contains("cycl"));
        for body in [
            "x = cut(import: absent)",
            "x = import(alias)\nuse alias = part(\"a.step\")",
            "x = import(\"../a.step\")",
            "use x = part(\"a.svg\")",
            "x = cut(import: \"a.svg\")",
            "x = import(\"scan.stl\", unit: \"mm\")\ny = import(\"scan.stl\", unit: \"inch\")",
            "use x = part(\"A.step\")",
            "use x = part(\"a.step\")\ny=import(\"data.bin\")",
        ] {
            let source = format!("partdown 3\npart \"Asset\" {{\n{body}\n}}");
            let asset = if body.contains("scan") {
                "scan.stl"
            } else if body.contains(".svg") {
                "a.svg"
            } else {
                "a.step"
            };
            assert!(analyze_project(&[("document.part", &source)], &[asset]).is_err(), "{body}");
        }
        let direct = "partdown 3\npart \"Bracket\" {use alias = part(\"a.step\")\nbody = cut(import: alias)}";
        analyze_project(&[("document.part", direct)], &["a.step"]).unwrap();
    }

    #[test]
    fn replay_view_rewrites_only_import_literals_including_nested_replacements() {
        let src = r#"partdown 3
assembly "Rig" {
    use stage = assembly("./motor.step", replace:[cap:part("../lid.part")])
    use clutch = part("small/../hub.part") // "./motor.step"
}"#;
        let out = canonicalize_imports("parts/rig.asm", src).unwrap();
        assert_eq!(
            out,
            src.replacen("./motor.step", "parts/motor.step", 1).replace("../lid.part", "lid.part").replace("small/../hub.part", "parts/hub.part")
        );
        let src = r#"partdown 3
part "Carrier" {
    use hub = part("hub.part")
    designation "hub.part"
    a = import("../base.step")
    b = cut(import:hub)
    c = cut(import:"cut.step")
    sketch rim on xy { d = import("label.svg") }
}"#;
        let out = canonicalize_imports("parts/stock.part", src).unwrap();
        assert_eq!(
            out,
            src.replacen("hub.part", "parts/hub.part", 1)
                .replace("../base.step", "base.step")
                .replace("cut.step", "parts/cut.step")
                .replace("label.svg", "parts/label.svg")
        );
        assert!(canonicalize_imports("document.part", src).is_err());
        assert!(resolve("../untrusted.part", "any.part").is_err());
        assert_eq!(resolve("parts/frame.asm", "../cover.part").unwrap(), "cover.part");
    }
}
