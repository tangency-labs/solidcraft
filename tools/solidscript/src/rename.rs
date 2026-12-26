//! Refactoring a definition and its references in immutable source snapshots.
//!
//! Keys only live for the duration of an edit. A reparse in the same file
//! order assigns the same keys in declaration order. Check *every* binding
//! before accepting a patch, including formerly unresolved identifiers.
use crate::{DefinitionKind, Dialect, ExprId, ExprKind, Item, Kind, SourceFile, links, parse_file};
use std::collections::HashMap;
use std::ops::Range;

type Key = usize;
type Result<T> = std::result::Result<T, String>;

/// Rename a fully qualified declaration, e.g. Plate.stock. No I/O.
/// A file with imports needs the complete set of sources via `project`.
pub fn rename(base: &str, current: &str, path: &str, name: &str) -> Result<String> {
    if base != current {
        return Err("source changed since the snapshot was taken".into());
    }
    project(&[("source.solid", current)], "source.solid", path, name)?.pop().ok_or_else(|| "missing source".into())
}

/// The caller provides the whole dependency set as project-relative paths
/// and UTF-8 snapshots. Results have the same order. Never read a path from
/// a model, or partially publish the buffers when a later file fails.
pub fn project(files: &[(&str, &str)], file: &str, path: &str, name: &str) -> Result<Vec<String>> {
    project_impl(files, None, file, path, name)
}

/// The asset-aware counterpart of project. Asset names and STEP member
/// selectors are external identifiers, and are never changed by a rename.
pub fn project_with_assets(files: &[(&str, &str)], assets: &[&str], file: &str, path: &str, name: &str) -> Result<Vec<String>> {
    project_impl(files, Some(assets), file, path, name)
}

fn project_impl(files: &[(&str, &str)], assets: Option<&[&str]>, file: &str, path: &str, name: &str) -> Result<Vec<String>> {
    if name.is_empty()
        || name.len() > crate::MAX_BYTES
        || !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("expected one identifier".into());
    }
    let before = Bindings::build(files, assets)?;
    let mut key = *before.roots.get(file).ok_or("source is outside the project")?;
    // A Partdown file has a single quoted title, which may itself contain dots.
    let mut suffix = path;
    if let Some((child, rest)) =
        before.nodes[key].children.iter().find_map(|(title, &node)| Some((node, path.strip_prefix(title)?.strip_prefix('.')?)))
    {
        key = child;
        suffix = rest;
    }
    for part in suffix.split('.') {
        key = before.nodes[key].children.get(part).copied().ok_or_else(|| format!("no declaration at {path}"))?;
    }
    let declaration = &before.nodes[key];
    if declaration.name == name {
        return Ok(files.iter().map(|(_, s)| s.to_string()).collect());
    }
    let parent = declaration.parent.ok_or("expected a declaration")?;
    if before.nodes[parent].children.contains_key(name) {
        return Err(format!("'{name}' already exists in that scope"));
    }
    let mut output = Vec::with_capacity(files.len());
    for ((_, text), refs) in files.iter().zip(&before.uses) {
        let mut last = 0;
        let mut buf = String::with_capacity(text.len());
        for r in refs.iter().filter(|r| r.key == Some(key)) {
            if text.get(r.span.clone()) != Some(declaration.name.as_str()) {
                return Err("invalid reference span".into());
            }
            let prefix = text.get(last..r.span.start).ok_or("overlapping edits")?;
            if buf.len() + prefix.len() + name.len() > crate::MAX_BYTES {
                return Err("renamed source exceeds 1 MiB".into());
            }
            buf.push_str(prefix);
            buf.push_str(name);
            last = r.span.end;
        }
        buf.push_str(text.get(last..).ok_or("invalid source boundary")?);
        output.push(buf);
    }
    let updated: Vec<_> = files.iter().zip(&output).map(|((path, _), src)| (*path, src.as_str())).collect();
    let after = Bindings::build(&updated, assets)?;
    if before.nodes.len() != after.nodes.len()
        || after.nodes[key].name != name
        || before.nodes.iter().zip(&after.nodes).any(|(a, b)| a.kind != b.kind || a.parent != b.parent || a.target != b.target)
    {
        return Err("rename changed the structure or target of a declaration".into());
    }
    for ((path, _), (old, new)) in files.iter().zip(before.uses.iter().zip(&after.uses)) {
        if old.len() != new.len() {
            return Err(format!("{path}: rename changed expression structure"));
        }
        if let Some((a, _)) = old.iter().zip(new).find(|(a, b)| a.key != b.key) {
            return Err(format!("{path}: rename would capture or drop a reference at byte {}", a.span.start));
        }
    }
    Ok(output)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    File,
    Scope,
    Formal,
    Formula,
    Definition(DefinitionKind),
    Local(Kind),
}

struct Node {
    visible_after: usize,
    name: String,
    kind: Owner,
    parent: Option<Key>,
    children: HashMap<String, Key>,
    // A link, occurrence, sketch call or alias exposes the destination scope.
    target: Option<Key>,
}

#[derive(Clone, Debug)]
struct Use {
    span: Range<usize>,
    key: Option<Key>,
}

#[derive(Default)]
struct Bindings {
    roots: HashMap<String, Key>,
    nodes: Vec<Node>,
    uses: Vec<Vec<Use>>,
    assembly_assets: std::collections::HashSet<Key>,
}

#[derive(Clone, Copy, Default)]
enum Lookup {
    #[default]
    Value,
    Constructor,
    Builtin,
    Selector(Key),
}

// Expressions are stored in a postorder arena. Mark their scopes once, then
// process them linearly even for very long infix and member expressions.
struct Context {
    root: Key,
    scopes: Vec<Option<Key>>,
    modes: Vec<Lookup>,
    // A declaration can forward another declaration's public fields.
    assigned: Vec<(Key, ExprId)>,
    links: HashMap<ExprId, Key>,
    explicit: Vec<Use>,
    overrides: Vec<(usize, Key, String)>,
    link_nodes: HashMap<usize, (Key, ExprId)>,
}

impl Bindings {
    fn declare(&mut self, parent: Option<Key>, name: &str, kind: Owner) -> Result<Key> {
        let key = self.nodes.len();
        if key >= 131072 {
            return Err("too many project declarations".into());
        }
        self.nodes.push(Node { visible_after: 0, name: name.into(), kind, parent, children: HashMap::new(), target: None });
        if let Some(p) = parent
            && self.nodes[p].children.insert(name.into(), key).is_some()
        {
            return Err(format!("duplicate declaration '{name}'"));
        }
        Ok(key)
    }

    fn local(&self, mut scope: Key, name: &str, at: usize, mode: Lookup) -> Option<Key> {
        loop {
            let node = &self.nodes[scope];
            if let Some(k) = node.children.get(name)
                && self.nodes[*k].visible_after <= at
                // A plot index or a formula argument binds values only. For
                // f(f), the callee can still be a formula outside that scope.
                && !(matches!(mode, Lookup::Constructor) && self.nodes[*k].kind == Owner::Formal)
            {
                return Some(*k);
            }
            scope = node.parent?;
        }
    }

    fn member(&self, mut base: Key, name: &str) -> Result<Option<Key>> {
        for _ in 0..=64 {
            let node = &self.nodes[base];
            if let Some(k) = node.children.get(name) {
                return Ok(Some(*k));
            }
            // Frames on a STEP assembly are declared in the importing file.
            // An identically named parameter is never an imported STEP field.
            if self.assembly_assets.contains(&base) {
                return Ok(node
                    .parent
                    .and_then(|parent| self.nodes[parent].children.get(name).copied())
                    .filter(|&k| self.nodes[k].kind == Owner::Local(Kind::Frame)));
            }
            let Some(next) = node.target else { return Ok(None) };
            base = next;
        }
        Err("cyclic or excessively deep alias chain".into())
    }

    fn items(&mut self, owner: Key, items: &[Item], ctx: &mut Context) -> Result<()> {
        for item in items {
            for &id in &item.values {
                ctx.scopes[id] = Some(owner);
            }
            let Some(span) = item.name_span.clone() else { continue };
            if item.kind == Kind::Override {
                // Shorthand inside config/pose is a reference into the parent.
                ctx.explicit.push(Use { span, key: None });
                ctx.overrides.push((ctx.explicit.len() - 1, owner, item.name.clone()));
                continue;
            }
            let key = self.declare(Some(owner), &item.name, Owner::Local(item.kind))?;
            self.nodes[key].visible_after = item.span.end;
            ctx.explicit.push(Use { span, key: Some(key) });
            if matches!(item.kind, Kind::Let | Kind::Feature | Kind::Entity | Kind::Occurrence | Kind::Pattern)
                && item.children.is_empty()
                && let Some(&first) = item.values.first()
            {
                ctx.assigned.push((key, first));
            }
            if item.kind == Kind::Use
                && let Some(&id) = item.values.first()
            {
                ctx.link_nodes.insert(item.span.start, (key, id));
            }
            self.items(key, &item.children, ctx)?;
        }
        Ok(())
    }

    fn build(files: &[(&str, &str)], assets: Option<&[&str]>) -> Result<Self> {
        let graph = match assets {
            Some(names) => links::analyze_project(files, names)?,
            None => links::analyze(files)?,
        };
        let mut this = Self::default();
        let mut docs = Vec::new();
        let mut contexts = Vec::new();
        let mut indices = HashMap::new();
        for (i, &(file, text)) in files.iter().enumerate() {
            let doc = parse_file(text).map_err(|e| format!("{file}: {e}"))?;
            let root = this.declare(None, file, Owner::File)?;
            indices.insert(file, i);
            this.roots.insert(file.to_owned(), root);
            let mut ctx = Context::new(root, &doc);
            for def in &doc.definitions {
                let key = this.declare(Some(root), &def.name, Owner::Definition(def.kind))?;
                ctx.explicit.push(Use { span: def.name_span.clone(), key: Some(key) });
                if let Some(id) = def.subject {
                    ctx.scopes[id] = Some(root);
                }
                this.items(key, &def.items, &mut ctx)?;
                if doc.dialect == Dialect::Partdown3 {
                    // A quoted document title never introduces a constructor or variable.
                    this.nodes[key].visible_after = usize::MAX;
                    for item in &def.items {
                        match item.kind {
                            Kind::Designation => {
                                let mut start = item.rhs.start;
                                for segment in text[item.rhs.clone()].split_inclusive('}') {
                                    if let Some((_, placeholder)) = segment.strip_suffix('}').and_then(|s| s.rsplit_once('{'))
                                        && let Some((field, _)) = placeholder.split_once(':')
                                        && !field.is_empty()
                                        && field.chars().all(crate::word_char)
                                    {
                                        let pos = start + segment.len() - 1 - placeholder.len();
                                        let binding = this.local(key, field, pos, Lookup::Value);
                                        ctx.explicit.push(Use { span: pos..pos + field.len(), key: binding });
                                    }
                                    start += segment.len();
                                }
                            }
                            Kind::Fabrication | Kind::Alternative => {
                                let mut end = item.span.start;
                                for &id in &item.values {
                                    let span = &doc.expressions[id].span;
                                    // Optional density after a material is an ordinary expression.
                                    if text[end..span.start].contains(':') {
                                        break;
                                    }
                                    ctx.modes[id] = Lookup::Builtin;
                                    end = span.end;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            for (slot, scope, name) in &ctx.overrides {
                ctx.explicit[*slot].key = this.local(*scope, name, ctx.explicit[*slot].span.start, Lookup::Value);
            }
            docs.push(doc);
            contexts.push(ctx);
        }
        for asset in graph.assets {
            if asset.operation == "assembly"
                && let Some(alias) = asset.alias
            {
                let root = this.roots[asset.file.as_str()];
                let owner = this.nodes[root].children.values().next().ok_or("missing assembly owner")?;
                let key = this.nodes[*owner].children.get(&alias).ok_or("missing imported assembly")?;
                this.assembly_assets.insert(*key);
            }
        }
        for link in graph.links {
            let i = indices[link.file.as_str()];
            let ctx = &mut contexts[i];
            let (alias, id) = ctx.link_nodes[&link.span.start];
            let target = this.nodes[this.roots[&link.target_file]].children[&link.target];
            this.nodes[alias].target = Some(target);
            ctx.links.insert(id, target);
        }
        for ((ctx, doc), &(_, src)) in contexts.iter_mut().zip(&docs).zip(files) {
            for &(key, id) in &ctx.assigned {
                if let ExprKind::Call { callee, .. } = doc.expressions[id].kind
                    && crate::syntax::spelling(src, doc, callee) == "formula"
                {
                    this.nodes[key].kind = Owner::Formula;
                }
            }
            ctx.propagate(doc, src, &mut this)?;
        }
        // Member references can cross definitions in either file order.
        // Resolve aliases to a fixed point within a bounded amount of work.
        let cost: usize = docs.iter().map(|d| d.expressions.len()).sum::<usize>() + this.nodes.len();
        let rounds = (8_000_000 / cost.max(1)).clamp(2, 65);
        for _ in 0..rounds {
            let mut changed = false;
            let mut uses = Vec::new();
            for ((ctx, doc), &(_, src)) in contexts.iter().zip(&docs).zip(files) {
                let (refs, values) = this.bind(ctx, doc, src)?;
                for &(key, value) in &ctx.assigned {
                    let target = values[value];
                    if target == Some(key) {
                        return Err("self-referential declaration".into());
                    }
                    if this.nodes[key].target != target {
                        changed = true;
                        this.nodes[key].target = target;
                    }
                }
                uses.push(refs);
            }
            if !changed {
                for refs in &mut uses {
                    refs.sort_unstable_by_key(|r| r.span.start);
                }
                this.uses = uses;
                return Ok(this);
            }
        }
        Err("project reference resolution exceeded the alias limit".into())
    }

    fn bind(&self, ctx: &Context, doc: &SourceFile, src: &str) -> Result<(Vec<Use>, Vec<Option<Key>>)> {
        let mut refs = ctx.explicit.clone();
        let mut values = vec![None; doc.expressions.len()];
        for (id, expr) in doc.expressions.iter().enumerate() {
            let scope = ctx.scopes[id].ok_or("expression has no owner")?;
            let span = expr.span.clone();
            let text = src.get(span.clone()).ok_or("invalid expression range")?;
            let mode = ctx.modes[id];
            if matches!(mode, Lookup::Builtin) {
                continue;
            }
            values[id] = match &expr.kind {
                ExprKind::Name => {
                    let key = match mode {
                        Lookup::Value => self.local(scope, text, span.start, mode),
                        Lookup::Constructor => self
                            .local(scope, text, span.start, mode)
                            .filter(|k| matches!(self.nodes[*k].kind, Owner::Formula | Owner::Local(Kind::Use)))
                            .or_else(|| self.nodes[ctx.root].children.get(text).copied().filter(|_| doc.dialect != Dialect::Partdown3)),
                        Lookup::Selector(key) => Some(key),
                        Lookup::Builtin => None,
                    };
                    refs.push(Use { span, key });
                    key
                }
                ExprKind::Member { base, member } => {
                    let key = match values[*base] {
                        Some(k) => self.member(k, member)?,
                        None => None,
                    };
                    let start = span.end.checked_sub(member.len()).ok_or("invalid member range")?;
                    refs.push(Use { span: start..span.end, key });
                    key
                }
                ExprKind::Group(value) | ExprKind::Index { base: value, .. } => values[*value],
                ExprKind::Call { callee, args } => {
                    let linked = ctx.links.get(&id).copied();
                    let constructor = linked.or(values[*callee]);
                    for arg in args {
                        if let (Some(label), Some(span)) = (&arg.label, &arg.label_span) {
                            if linked.is_some()
                                && (label == "definition"
                                    || doc.dialect == Dialect::Partdown3 && matches!(label.as_str(), "copies" | "mirror" | "material"))
                            {
                                continue;
                            }
                            let key = match constructor {
                                Some(k) => self.member(k, label)?,
                                None => None,
                            }
                            .filter(|key| self.nodes[*key].kind == Owner::Local(Kind::Param));
                            refs.push(Use { span: span.clone(), key });
                        }
                    }
                    constructor
                }
                _ => None,
            };
        }
        Ok((refs, values))
    }
}

impl Context {
    fn new(root: Key, doc: &SourceFile) -> Self {
        Self {
            root,
            scopes: vec![None; doc.expressions.len()],
            modes: vec![Lookup::Value; doc.expressions.len()],
            assigned: vec![],
            links: HashMap::new(),
            explicit: vec![],
            overrides: vec![],
            link_nodes: HashMap::new(),
        }
    }

    fn propagate(&mut self, doc: &SourceFile, src: &str, table: &mut Bindings) -> Result<()> {
        for (id, expr) in doc.expressions.iter().enumerate().rev() {
            let scope = self.scopes[id].ok_or("expression has no owner")?;
            let mut child = |i| self.scopes[i] = Some(scope);
            match &expr.kind {
                ExprKind::List(ids) => {
                    for &i in ids {
                        child(i);
                    }
                }
                ExprKind::Group(i) | ExprKind::Unary { operand: i, .. } => child(*i),
                ExprKind::Member { base, .. } => {
                    child(*base);
                    if matches!(self.modes[id], Lookup::Builtin) {
                        self.modes[*base] = Lookup::Builtin;
                    }
                }
                ExprKind::Binary { left, right, .. } | ExprKind::Index { base: left, index: right } => {
                    child(*left);
                    child(*right);
                    if matches!(self.modes[id], Lookup::Builtin) {
                        self.modes[*left] = Lookup::Builtin;
                    }
                }
                ExprKind::Call { callee, args } => {
                    child(*callee);
                    if let Some((formals, body)) = crate::syntax::binder(crate::syntax::spelling(src, doc, *callee), args) {
                        // An anonymous lexical scope cannot be reached as a model member.
                        let local = table.declare(None, "", Owner::Scope)?;
                        table.nodes[local].parent = Some(scope);
                        self.modes[*callee] = Lookup::Builtin;
                        for arg in args {
                            self.scopes[arg.value] = Some(scope);
                        }
                        self.scopes[body] = Some(local);
                        for arg in formals {
                            table.declare(Some(local), crate::syntax::spelling(src, doc, arg.value), Owner::Formal)?;
                            self.scopes[arg.value] = Some(local);
                        }
                        continue;
                    }
                    // Command namespaces such as solid.box and kernel.* are not variable references.
                    let op = crate::syntax::spelling(src, doc, *callee);
                    let pd = doc.dialect == Dialect::Partdown3;
                    let external = pd && matches!(op, "part" | "assembly");
                    // A nested replacement can also bind named parameter overrides.
                    if external
                        && !self.links.contains_key(&id)
                        && let Some(path) = args
                            .first()
                            .map(|a| crate::syntax::spelling(src, doc, a.value))
                            .and_then(|v| v.strip_prefix('"'))
                            .and_then(|v| v.strip_suffix('"'))
                        && let Ok(path) = links::resolve(&table.nodes[self.root].name, path)
                        && let Some(root) = table.roots.get(&path)
                        && table.nodes[*root].children.len() == 1
                        && let Some(&target) = table.nodes[*root].children.values().next()
                    {
                        self.links.insert(id, target);
                    }
                    let link = self.links.get(&id).copied();
                    self.modes[*callee] = if pd && matches!(doc.expressions[*callee].kind, ExprKind::Member { .. }) {
                        Lookup::Value
                    } else if !external && link.is_none() && doc.expressions[*callee].kind == ExprKind::Name {
                        Lookup::Constructor
                    } else {
                        Lookup::Builtin
                    };
                    for arg in args {
                        child(arg.value);
                        if external && let ExprKind::List(entries) = &doc.expressions[arg.value].kind {
                            for &entry in entries {
                                match (arg.label.as_deref(), &doc.expressions[entry].kind) {
                                    (Some("only" | "without"), _) => self.modes[entry] = Lookup::Builtin,
                                    (Some("replace" | "material"), ExprKind::Binary { op, left, .. }) if op == ":" => {
                                        self.modes[*left] = Lookup::Builtin
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if let Some(key) = link
                            && arg.label.as_deref() == Some("definition")
                        {
                            self.modes[arg.value] = Lookup::Selector(key);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONVEYOR: &str = include_str!("../../../docs/solidscript/examples/conveyor.solid");

    #[test]
    fn sketch_references_cross_assembly_occurrences_patterns_and_drawings() {
        let src = CONVEYOR;
        let rename_field = rename(src, src, "Frame.base.width", "side").unwrap();
        assert_eq!(rename_field, src.replace("width", "side"));
        let rename_entity = rename(src, src, "Ring.bore", "inside").unwrap();
        assert_eq!(rename_entity, src.replace("bore = circle", "inside = circle").replace(".profile.bore.diameter", ".profile.inside.diameter"));
        let rename_param = rename(src, src, "Ring.diameter", "od").unwrap();
        assert!(rename_param.contains("outside = circle(center: [0mm, 0mm], diameter: od)"));
        assert!(rename_param.contains("profile = Ring(od: diameter)"));
        assert!(rename_param.contains("roller = Sleeve(diameter: diameter)"));
        assert_eq!(rename(&rename_param, &rename_param, "Ring.od", "diameter").unwrap(), src);
        let variant = rename(src, src, "Conveyor.span", "length").unwrap();
        assert!(variant.contains("length = 260mm"));
        assert!(variant.contains("dimension Conveyor.length"));
        let def = rename(src, src, "Conveyor", "Line").unwrap();
        assert_eq!(def, src.replace("Conveyor", "Line"));
        let view = rename(src, src, "Shop.front", "face_view").unwrap();
        assert_eq!(view, src.replace("front", "face_view"));
    }

    #[test]
    fn keeps_roles_commands_and_comments_intact() {
        let text = concat!(
            "solidscript 1\r\npart A {\r\n",
            "  // top stays 無\r\n  top = box(10mm, 3mm, 2mm)\r\n",
            "  solid = solid.offset_face(faces: [top.top], distance: 1mm)\r\n",
            "  output [top, solid, \"top\"]\r\n}\r\npart B { top = box(1,2,3) }"
        );
        let changed = rename(text, text, "A.top", "slab").unwrap();
        assert_eq!(changed, text.replacen("top = box", "slab = box", 1).replace("top.top", "slab.top").replace("[top, solid", "[slab, solid"));
        let changed = rename(text, text, "A.solid", "push").unwrap();
        assert!(changed.contains("push = solid.offset_face"));
    }

    #[test]
    fn detects_capture_in_both_directions_and_rejects_injection() {
        let src = "solidscript 1\npart P { param width = 4mm; sketch s on XY {param size = 1mm; let d = width + size} }";
        for (path, new) in [
            ("P.width", "size"),
            ("P.s.size", "width"),
            ("P.s.d", "size"),
            ("P.width", "x.y"),
            ("P.width", "part"),
            ("P.width", "y; let x"),
            ("P.missing", "x"),
            ("P.width", "2x"),
        ] {
            assert!(rename(src, src, path, new).is_err(), "{path} -> {new}");
        }
        assert!(rename(src, &format!("{src}\n"), "P.width", "x").is_err());
        let stub = format!("{src}\nstudy Test of P {{ load P.width }}");
        assert!(rename(&stub, &stub, "P.width", "x").is_err());
        let external = "solidscript 1\nassembly A { use m = part(\"missing.solid\") }";
        assert!(rename(external, external, "A.m", "n").is_err());
    }

    #[test]
    fn rename_across_file_overrides_aliases_and_transitive_links() {
        let p = "solidscript 1\npart Plate {param thick = 1mm; stock = box(2mm,3mm,thick)}";
        let a = "solidscript 1\nassembly Base { use piece = part(\"p.solid\",definition: Plate, thick: 2mm); ground piece }";
        let b =
            "solidscript 1\nassembly Rack { use base = assembly(\"a.solid\"); let local = base.piece; check local.thick; check base.piece.thick }";
        let files = [("b.solid", b), ("a.solid", a), ("p.solid", p)];
        let out = project(&files, "p.solid", "Plate.thick", "t").unwrap();
        assert_eq!(out, [b.replace("thick", "t"), a.replace("thick", "t"), p.replace("thick", "t")]);
        let out = project(&files, "p.solid", "Plate", "Panel").unwrap();
        assert_eq!(out, [b.to_string(), a.replace("Plate", "Panel"), p.replace("Plate", "Panel")]);
        let out = project(&files, "a.solid", "Base.piece", "member").unwrap();
        assert_eq!(out, [b.replace("piece", "member"), a.replace("piece", "member"), p.to_owned()]);
        assert!(project(&files, "a.solid", "Base.piece.thick", "t").is_err());
    }

    #[test]
    fn later_shadow_does_not_capture_earlier_expression() {
        let src = "solidscript 1\npart A {param size = 3mm; sketch s on XY {check size; let size = size * 2; check size}}";
        assert_eq!(
            rename(src, src, "A.size", "span").unwrap(),
            "solidscript 1\npart A {param span = 3mm; sketch s on XY {check span; let size = span * 2; check size}}"
        );
    }

    #[test]
    fn shadowing_leaves_the_inner_declaration_intact() {
        let src = "solidscript 1\npart Part {param size = 3mm; sketch s on XY {param size = 2mm; check size}; check size; check s.size}";
        let out = rename(src, src, "Part.size", "gauge").unwrap();
        assert_eq!(out, "solidscript 1\npart Part {param gauge = 3mm; sketch s on XY {param size = 2mm; check size}; check gauge; check s.size}");
    }

    #[test]
    fn asset_members_and_nested_replacement_keywords_have_distinct_owners() {
        let source = r#"partdown 3
assembly "Kit" {
    param seal = 3 mm
    use kit = assembly("kit.step", only:[seal], replace:[seal[1]:part("lid.part", rise:seal)], material:[seal:"Rubber"])
    check clearance(kit.seal, ground) >= seal
}"#;
        let lid = "partdown 3\npart \"Top\" {param rise = 2 mm}";
        let files = [("document.part", source), ("lid.part", lid)];
        let output = project_with_assets(&files, &["kit.step"], "document.part", "Kit.seal", "offset").unwrap();
        assert_eq!(output[0], source.replace("param seal", "param offset").replace("rise:seal", "rise:offset").replace(">= seal", ">= offset"));
        let output = project_with_assets(&files, &["kit.step"], "lid.part", "Top.rise", "height").unwrap();
        assert_eq!(output[0], source.replace("rise:", "height:"));
        assert_eq!(output[1], lid.replace("rise", "height"));
    }

    #[test]
    fn assembly_asset_uses_frames_in_its_importing_file() {
        let src = r#"partdown 3
assembly "Unit" {
    use motor = assembly("motor.step")
    frame location = place(origin:[0,0,5 mm])
    joint mount = fixed(motor.location,motor.world)
}"#;
        let out = project_with_assets(&[("document.part", src)], &["motor.step"], "document.part", "Unit.location", "seat").unwrap();
        assert_eq!(out[0], src.replace("location", "seat"));
    }
}
