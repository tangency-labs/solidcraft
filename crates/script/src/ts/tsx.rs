//! Opt-in TSX documents. Parse a closed expression grammar with Oxc, then run the
//! shared client compiler in an isolated QuickJS profile with no host functions.
//! Only generated calls, JSON literals and checked model references cross that boundary.
use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use serde_json::{Value, json};

use super::{TsLimits, TsProfile, TsRuntime, strip};
use crate::Run;

/// Keep parser work bounded even before QuickJS can enforce its own budget.
pub const MAX_BYTES: usize = super::TS_CEILING.source_bytes;

/// Return { parameters, nodes, sourceIds, commands }. No commands run here.
/// Run on a worker with a 16 MiB stack, as for Code Mode.
pub fn compile(source: &str, overrides: &Value, run: &Run) -> Result<Value, String> {
    compile_with_assets(source, overrides, &BTreeMap::new(), run)
}

/// Bind named native designs selected by the host. Source cannot supply paths.
pub fn compile_with_assets(source: &str, overrides: &Value, assets: &BTreeMap<String, String>, run: &Run) -> Result<Value, String> {
    if source.len() > MAX_BYTES {
        return Err(format!("TSX exceeds the {MAX_BYTES} byte source budget"));
    }
    if assets.iter().any(|(k, v)| {
        k.len() > 128
            || !k.starts_with(|c: char| c.is_ascii_alphabetic())
            || !k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            || v.len() > 4096
            || !v.rsplit_once('.').is_some_and(|(_, ext)| ["sc", "scprt", "scasm"].iter().any(|s| ext.eq_ignore_ascii_case(s)))
    }) {
        return Err("expected named native .sc, .scprt or .scasm design assets".into());
    }
    if !overrides.as_object().is_some_and(|m| m.iter().all(|(k, v)| k.len() <= 128 && v.is_number())) {
        return Err("expected numeric parameter overrides".into());
    }
    let asset_bytes = assets.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>();
    let override_bytes = overrides.as_object().into_iter().flat_map(|m| m.keys()).map(|k| k.len() + 1).sum::<usize>();
    if asset_bytes.saturating_add(override_bytes) > MAX_BYTES {
        return Err("TSX asset bindings and overrides exceed the input budget".into());
    }
    preflight(source, run)?;
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, source, SourceType::tsx()).parse();
    if let Some(e) = parsed.diagnostics.errors().next() {
        let (l, c) = strip::line_col(source, e.labels.first().map_or(0, |l| l.offset() as usize));
        return Err(format!("{l}:{c}: {}", e.message));
    }
    let script = Document::default().lower(&parsed.program, overrides, &json!(assets))?;
    let limits = TsLimits { source_bytes: MAX_BYTES, output_bytes: super::TS_CEILING.output_bytes, wall_ms: 30_000, ..TsLimits::agent() };
    if script.len() > limits.source_bytes {
        return Err(format!("Lowered TSX needs {} bytes, exceeding the {} byte script budget", script.len(), limits.source_bytes));
    }
    if run.stop.as_ref().is_some_and(|stop| stop()) {
        return Err("TSX compilation cancelled".into());
    }
    let profile = TsProfile::new(limits).prelude("solidcraft.ts", &client());
    let rt = TsRuntime::new(profile).map_err(|e| e.to_string())?;
    rt.evaluate(&script, run, true).map(|out| out.value).map_err(|e| e.to_string())
}

// These trusted files share one lexical scope. Their imports are single-line
// declarations. Code Mode strips the types and refuses any remaining imports.
fn client() -> String {
    [
        include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/src/element.ts")),
        include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/src/params.ts")),
        include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/src/native.ts")),
        include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/src/refs.ts")),
        include_str!(concat!(env!("OUT_DIR"), "/package-inputs/typescript/src/compile.ts")),
        include_str!("tsx-client.js"),
    ]
    .iter()
    .flat_map(|file| file.lines())
    .filter(|line| !line.starts_with("import "))
    .map(|line| line.strip_prefix("export ").unwrap_or(line))
    .collect::<Vec<_>>()
    .join("\n")
}

/// The parser recurses on nested expressions, tags and unary operators. Charge depth,
/// not siblings. In particular, flat native sequences and arrays of points can be
/// long. Oxc still parses the grammar, and only Document emits the trusted script.
fn preflight(source: &str, run: &Run) -> Result<(), String> {
    let mut chars = source.char_indices().peekable();
    let mut delimiters: Vec<(char, usize, bool)> = Vec::new();
    let mut cost = 0usize;
    let mut inherited = 0usize;
    let mut in_word = false;
    let mut element_body = false;
    let mut check_at = 0;
    while let Some((offset, ch)) = chars.next() {
        if offset >= check_at {
            if run.stop.as_ref().is_some_and(|stop| stop()) {
                return Err("TSX compilation cancelled".into());
            }
            check_at = offset + 4096;
        }
        let problem = |reason: &str| {
            let (l, c) = strip::line_col(source, offset);
            format!("{l}:{c}: {reason}")
        };
        if element_body && !ch.is_whitespace() && !matches!(ch, '<' | '{') {
            return Err(problem("expected a child element or JSX comment"));
        }
        if ch.is_alphanumeric() || matches!(ch, '_' | '$') {
            if !in_word {
                if delimiters.is_empty() && source.get(offset..).is_some_and(|s| s.starts_with("const ")) {
                    cost = 0;
                }
                cost += 1;
            }
            in_word = true;
        } else {
            in_word = false;
            match ch {
                '"' | '\'' => loop {
                    match chars.next() {
                        Some((_, q)) if q == ch => break,
                        Some((_, '\\')) => {
                            if matches!(delimiters.last(), Some(('<', ..))) {
                                return Err(problem("use braces around escaped strings in JSX attributes"));
                            }
                            chars.next();
                        }
                        Some(_) => (),
                        None => return Err(problem("unterminated string")),
                    }
                },
                '/' if chars.next_if(|&(_, c)| c == '/').is_some() => {
                    chars.find(|&(_, c)| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'));
                }
                '/' if chars.next_if(|&(_, c)| c == '*').is_some() => {
                    while let Some((_, c)) = chars.next() {
                        if c == '*' && chars.next_if(|&(_, t)| t == '/').is_some() {
                            break;
                        }
                    }
                }
                '<' if chars.next_if(|&(_, c)| c == '/').is_some() => {
                    let Some(('<', previous, _)) = delimiters.pop() else { return Err(problem("unexpected closing tag")) };
                    inherited -= previous;
                    element_body = false;
                    cost = 0;
                }
                '/' if chars.next_if(|&(_, c)| c == '>').is_some() => {
                    let Some(('<', previous, body)) = delimiters.pop() else { return Err(problem("unexpected end of tag")) };
                    inherited -= previous;
                    element_body = body;
                    cost = previous;
                }
                '>' if matches!(delimiters.last(), Some(('<', ..))) => {
                    element_body = true;
                    cost = 0;
                }
                '(' | '[' | '{' | '<' => {
                    inherited += cost;
                    delimiters.push((ch, cost, element_body));
                    element_body = false;
                    cost = 0;
                }
                ')' | ']' | '}' => {
                    let Some((open, previous, body)) = delimiters.pop() else { return Err(problem("unexpected closing delimiter")) };
                    inherited -= previous;
                    element_body = body;
                    if !matches!((open, ch), ('(', ')') | ('[', ']') | ('{', '}')) {
                        return Err(problem("mismatched delimiters"));
                    }
                    cost = previous;
                }
                ',' | ';' => cost = 0,
                '/' | '`' | '!' | '~' | '?' | '|' | '&' | '^' | '%' | '\\' => return Err(problem("unsupported TSX operator")),
                c if c.is_whitespace() => (),
                _ => cost += 1,
            }
        }
        if delimiters.len() > 64 || inherited + cost > 128 {
            return Err(problem("TSX expression or tag nesting too deep"));
        }
    }
    Ok(())
}

#[derive(Default)]
struct Document {
    // Byte offsets of line starts. Rescanning the prefix for every attribute
    // made source locations quadratic in the number of operations.
    lines: Vec<usize>,
    imports: BTreeMap<String, String>,
    bindings: BTreeSet<String>,
    descriptors: BTreeMap<String, String>,
    tokens: BTreeMap<String, (String, String)>,
    assigned: BTreeSet<String>,
    declarations: Vec<String>,
}

type Code = Result<String, String>;

impl Document {
    fn line_col(&self, at: usize) -> (usize, usize) {
        let line = self.lines.partition_point(|start| *start <= at);
        let start = self.lines.get(line.saturating_sub(1)).copied().unwrap_or_default();
        (line, at - start + 1)
    }

    fn span(&self, node: &impl GetSpan) -> String {
        let s = node.span();
        let (l, c) = self.line_col(s.start as usize);
        let (end_l, end_c) = self.line_col(s.end as usize);
        format!("{l}:{c}-{end_l}:{end_c}")
    }

    fn declaration(&mut self, v: &VariableDeclaration<'_>, label: &str) -> Result<(), String> {
        let [d] = v.declarations.as_slice() else { return Err("one component or ref declaration per const".into()) };
        let (BindingPattern::BindingIdentifier(id), Some(Expression::CallExpression(call))) = (&d.id, &d.init) else {
            return Err("expected const name = ref(Source) or defineComponent({...})".into());
        };
        let key = id.name.as_str();
        if v.kind != VariableDeclarationKind::Const
            || v.declare
            || self.imports.contains_key(key)
            || self.tokens.contains_key(key)
            || self.descriptors.contains_key(key)
            || matches!(key, "params" | "sourceIds" | "__proto__" | "constructor" | "prototype")
        {
            return Err(format!("duplicate or invalid declaration {key}"));
        }
        let slot = format!("scDecl{}", self.declarations.len());
        let initializer = if self.check_helper(call, "defineComponent", 1).is_ok() {
            let [Argument::ObjectExpression(obj)] = call.arguments.as_slice() else { return Err("expected a literal component descriptor".into()) };
            let Some(expr) = call.arguments.first().and_then(Argument::as_expression) else { return Err("missing descriptor".into()) };
            if obj.properties.len() != 3 {
                return Err("expected name, box and ports".into());
            }
            self.descriptors.insert(key.into(), slot.clone());
            format!("defineComponent({})", Self::literal(expr, 0)?)
        } else {
            if self.check_helper(call, "ref", 1).is_err() && self.check_helper(call, "useRef", 1).is_err() {
                return Err("expected imported ref, useRef or defineComponent".into());
            }
            let [Argument::Identifier(source)] = call.arguments.as_slice() else { return Err("ref expects a named component descriptor".into()) };
            let name = source.name.as_str();
            let descriptor = self.descriptors.get(name).ok_or_else(|| format!("unknown component source {name}"))?;
            self.tokens.insert(key.into(), (slot.clone(), label.into()));
            format!("bindRef({descriptor},{},{})", json!(key), json!(label))
        };
        self.declarations.push(format!("const {slot} = {initializer};"));
        Ok(())
    }

    fn lower(&mut self, p: &Program<'_>, overrides: &Value, assets: &Value) -> Code {
        self.lines.push(0);
        for (at, c) in p.source_text.char_indices() {
            if matches!(c, '\n' | '\u{2028}' | '\u{2029}') || (c == '\r' && p.source_text.as_bytes().get(at + 1) != Some(&b'\n')) {
                self.lines.push(at + c.len_utf8());
            }
        }
        let mut schema = None;
        let mut ids = None;
        let mut model = None;
        if !p.directives.is_empty() || p.hashbang.is_some() {
            return Err("directives and shebangs are not supported".into());
        }
        for s in &p.body {
            let at = self.line_col(s.span().start as usize).0;
            match s {
                Statement::ImportDeclaration(d)
                    if d.source.value == "solidcraft" && !d.import_kind.is_type() && d.with_clause.is_none() && d.phase.is_none() =>
                {
                    let specs = d.specifiers.as_ref().filter(|v| !v.is_empty()).ok_or("expected named imports from solidcraft")?;
                    for spec in specs {
                        let ImportDeclarationSpecifier::ImportSpecifier(item) = spec else {
                            return Err(format!("line {at}: only named value imports from solidcraft"));
                        };
                        let name = item.imported.name().to_string();
                        let alias = item.local.name.to_string();
                        if item.import_kind.is_type()
                            || !matches!(name.as_str(), "model" | "defineParams" | "ref" | "useRef" | "defineComponent" | "Pelvis" | "Leg")
                            || matches!(alias.as_str(), "params" | "sourceIds")
                            || !self.declarations.is_empty()
                            || model.is_some()
                            || self.imports.contains_key(&alias)
                            || self.imports.values().any(|v| v == &name)
                        {
                            return Err(format!("{}: unsupported or duplicate import {name} as {alias}", self.span(item.as_ref())));
                        }
                        if matches!(name.as_str(), "Pelvis" | "Leg") {
                            self.descriptors.insert(alias.clone(), name.clone());
                        }
                        self.imports.insert(alias, name);
                    }
                }
                Statement::VariableDeclaration(v) if model.is_none() => {
                    let label = self.span(v.as_ref());
                    self.declaration(v, &label).map_err(|why| format!("{label}: {why}"))?;
                }
                Statement::ExportDeclaration(d) => {
                    let Declaration::VariableDeclaration(v) = &d.declaration else {
                        return Err(format!("line {at}: expected export const params or sourceIds"));
                    };
                    let [decl] = v.declarations.as_slice() else { return Err(format!("line {at}: export one declaration at a time")) };
                    let (BindingPattern::BindingIdentifier(id), Some(init)) = (&decl.id, &decl.init) else {
                        return Err(format!("line {at}: expected an initialized constant"));
                    };
                    if v.kind != VariableDeclarationKind::Const || v.declare {
                        return Err(format!("line {at}: expected const"));
                    }
                    match id.name.as_str() {
                        "sourceIds" if ids.is_none() => ids = Some(Self::literal(init, 0)?),
                        "params" if schema.is_none() => {
                            let Expression::CallExpression(call) = init else { return Err(format!("line {at}: expected defineParams(...)")) };
                            self.check_helper(call, "defineParams", 1)?;
                            let Some(arg) = call.arguments.first().and_then(Argument::as_expression) else { return Err("missing schema".into()) };
                            schema = Some(Self::literal(arg, 0)?);
                        }
                        _ => return Err(format!("line {at}: unsupported or duplicate export {}", id.name)),
                    }
                }
                Statement::ExportDefaultDeclaration(d) if model.is_none() => {
                    let ExportDefaultDeclarationKind::CallExpression(call) = &d.declaration else {
                        return Err("expected export default model(...)".into());
                    };
                    self.check_helper(call, "model", 2)?;
                    let [Argument::Identifier(key), Argument::ArrowFunctionExpression(draw)] = call.arguments.as_slice() else {
                        return Err("expected model(params, ({...}) => <part ...>)".into());
                    };
                    if key.name != "params" || draw.r#async || draw.params.rest.is_some() {
                        return Err("expected synchronous model(params, ...)".into());
                    }
                    let [arg] = draw.params.items.as_slice() else { return Err("expected one destructured parameter object".into()) };
                    let BindingPattern::ObjectPattern(obj) = &arg.pattern else { return Err("destructure the named parameters".into()) };
                    if obj.rest.is_some() || arg.initializer.is_some() {
                        return Err("rest and default bindings are not supported".into());
                    }
                    for b in &obj.properties {
                        let BindingPattern::BindingIdentifier(id) = &b.value else { return Err("expected a named parameter".into()) };
                        if self.tokens.contains_key(id.name.as_str()) || self.descriptors.contains_key(id.name.as_str()) {
                            return Err(format!("{}: parameter shadows component binding {}", self.span(b), id.name));
                        }
                        if !b.shorthand || !self.bindings.insert(id.name.to_string()) {
                            return Err(format!("line {at}: expected distinct shorthand bindings"));
                        }
                    }
                    let Some(Expression::JSXElement(root)) = draw.body.as_expression().map(Expression::without_parentheses) else {
                        return Err(format!("line {at}: model must directly return JSX"));
                    };
                    model = Some(self.element(root, 0)?);
                }
                _ => return Err(format!("line {at}: expected named imports from solidcraft, params, optional sourceIds and a default model")),
            }
        }
        let schema = schema.ok_or("missing params declaration")?;
        let root = model.ok_or("missing default model")?;
        let ids = ids.as_deref().unwrap_or("null");
        let keys = json!(self.bindings);
        for (name, (_, location)) in &self.tokens {
            if !self.assigned.contains(name) {
                return Err(format!("{location}: unbound ref {name}, add ref={{{name}}} to a component"));
            }
        }
        let prefix = self.declarations.join("\n");
        Ok(format!("{prefix}\ncompilePlate({schema}, {keys}, input => {root}, {ids}, {overrides}, {assets})"))
    }

    fn check_helper(&self, call: &CallExpression<'_>, name: &str, arity: usize) -> Result<(), String> {
        if matches!(&call.callee, Expression::Identifier(id) if self.imports.get(id.name.as_str()).is_some_and(|v| v == name))
            && !call.optional
            && call.arguments.len() == arity
        {
            Ok(())
        } else {
            Err(format!("expected a direct call to imported {name} with {arity} arguments"))
        }
    }

    // Preserve declaration order. Never paste source text into the generated script.
    fn literal(x: &Expression<'_>, depth: usize) -> Code {
        if depth > 5 {
            return Err("schema nesting is too deep".into());
        }
        match x {
            Expression::TSAsExpression(a) => Self::literal(&a.expression, depth + 1),
            Expression::ObjectExpression(obj) => {
                let mut keys = BTreeSet::new();
                let mut fields = Vec::new();
                for item in &obj.properties {
                    let ObjectPropertyKind::ObjectProperty(k) = item else { return Err("object spreads are not supported".into()) };
                    let key = match &k.key {
                        PropertyKey::StaticIdentifier(i) => i.name.to_string(),
                        PropertyKey::StaticStringLiteral(s) => s.value.as_str().ok_or("invalid string key")?.to_string(),
                        _ => return Err("expected a static key".into()),
                    };
                    if k.shorthand || key == "__proto__" || !keys.insert(key.clone()) {
                        return Err(format!("unsupported or duplicate key {key}"));
                    }
                    fields.push(format!("{}:{}", json!(key), Self::literal(&k.value, depth + 1)?));
                }
                Ok(format!("{{{}}}", fields.join(",")))
            }
            Expression::ArrayExpression(a) if a.elements.len() == 3 => {
                let values = a
                    .elements
                    .iter()
                    .map(|v| Self::literal(v.as_expression().ok_or("expected literal vector")?, depth + 1))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(format!("[{}]", values.join(",")))
            }
            Expression::NumericLiteral(n) if n.value.is_finite() => Ok(n.value.to_string()),
            Expression::StringLiteral(s) => Ok(json!(s.value.as_str().ok_or("invalid string")?).to_string()),
            Expression::BooleanLiteral(b) => Ok(b.value.to_string()),
            Expression::UnaryExpression(u) if u.operator.as_str() == "-" && matches!(u.argument, Expression::NumericLiteral(_)) => {
                Ok(format!("-{}", Self::literal(&u.argument, depth + 1)?))
            }
            _ => Err("expected a finite literal or a static parameter declaration".into()),
        }
    }

    fn value(&self, x: &Expression<'_>, depth: usize) -> Code {
        if depth > 16 {
            return Err("expression too deep".into());
        }
        let next = |e| self.value(e, depth + 1);
        match x.without_parentheses() {
            Expression::Identifier(id) if self.bindings.contains(id.name.as_str()) => Ok(format!("input[{}]", json!(id.name.as_str()))),
            Expression::Identifier(id) => Err(format!("unbound model parameter {}", id.name)),
            Expression::ObjectExpression(obj) => {
                let mut keys = BTreeSet::new();
                let mut fields = Vec::new();
                for item in &obj.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = item else { return Err("object spreads are not supported".into()) };
                    let key = match &p.key {
                        PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                        PropertyKey::StaticStringLiteral(s) => s.value.as_str().ok_or("invalid key")?,
                        _ => return Err("expected a static field name".into()),
                    };
                    if matches!(key, "__proto__" | "constructor" | "prototype") || !keys.insert(key) {
                        return Err(format!("invalid or duplicate field {key}"));
                    }
                    fields.push(format!("{}:{}", json!(key), next(&p.value)?));
                }
                Ok(format!("{{{}}}", fields.join(",")))
            }
            Expression::ArrayExpression(a) => {
                let items = a
                    .elements
                    .iter()
                    .map(|i| next(i.as_expression().ok_or("expected a vector without spreads or holes")?))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(format!("[{}]", items.join(",")))
            }
            Expression::UnaryExpression(u) if u.operator.as_str() == "-" => Ok(format!("product({},-1)", next(&u.argument)?)),
            Expression::BinaryExpression(b) if b.operator.as_str() == "*" => Ok(format!("product({},{})", next(&b.left)?, next(&b.right)?)),
            Expression::CallExpression(c) if !c.optional => {
                let (Expression::StaticMemberExpression(m), [arg]) = (&c.callee, c.arguments.as_slice()) else {
                    return Err("only symbolic .mul, .add and .sub calls are supported".into());
                };
                let op = m.property.name.as_str();
                if m.optional || !matches!(op, "mul" | "add" | "sub") {
                    return Err(format!("unsupported method {op}"));
                }
                Ok(format!("arithmetic({},{},{})", next(&m.object)?, json!(op), next(arg.as_expression().ok_or("unsupported spread")?)?))
            }
            Expression::NumericLiteral(_) | Expression::BooleanLiteral(_) | Expression::StringLiteral(_) => Self::literal(x.without_parentheses(), 0),
            _ => Err("expected a named input, literal, vector or symbolic arithmetic".into()),
        }
    }

    fn attribute(&mut self, tag: &str, key: &str, x: &Expression<'_>, at: &str) -> Code {
        match (tag, key, x.without_parentheses()) {
            ("component", "source", Expression::Identifier(id)) => {
                self.descriptors.get(id.name.as_str()).cloned().ok_or_else(|| format!("unknown component source {}", id.name))
            }
            ("component", "ref", Expression::Identifier(id)) => {
                let name = id.name.as_str();
                let (slot, _) = self.tokens.get(name).ok_or_else(|| format!("unknown ref {name}"))?;
                if !self.assigned.insert(name.into()) {
                    return Err(format!("duplicate ref binding {name}"));
                }
                Ok(slot.clone())
            }
            ("component", "source" | "ref", _) => Err("expected a named component or ref".into()),
            ("revolute", "parent" | "child", Expression::StaticMemberExpression(m)) if !m.optional => {
                let Expression::Identifier(id) = &m.object else { return Err("expected ref.member".into()) };
                let (slot, _) = self.tokens.get(id.name.as_str()).ok_or_else(|| format!("unknown ref {}", id.name))?;
                let member = m.property.name.as_str();
                Ok(format!("checkedMember({slot},{},{})", json!(member), json!(format!("model.tsx:{at} {tag}.{key}"))))
            }
            ("revolute", "parent" | "child", Expression::StringLiteral(_)) => Self::literal(x.without_parentheses(), 0),
            ("revolute", "parent" | "child", _) => Err("expected occurrence.port string or ref.member".into()),
            _ => self.value(x, 0),
        }
    }

    fn element(&mut self, e: &JSXElement<'_>, depth: usize) -> Code {
        let at = self.line_col(e.span().start as usize).0;
        let open = &e.opening_element;
        let JSXElementName::Identifier(name) = &open.name else { return Err(format!("line {at}: expected an intrinsic SolidCraft element")) };
        let tag = name.name.as_str();
        if depth > 2 || open.type_arguments.is_some() {
            return Err(format!("line {at}: unsupported nesting or type arguments"));
        }
        let mut fields = Vec::new();
        let mut keys = BTreeSet::new();
        let mut spans = BTreeMap::new();
        for a in &open.attributes {
            let JSXAttributeItem::Attribute(attr) = a else { return Err(format!("line {at}: spreads are not supported")) };
            let JSXAttributeName::Identifier(k) = &attr.name else { return Err(format!("line {at}: invalid attribute name")) };
            let key = k.name.as_str();
            let site = self.span(attr.as_ref());
            if matches!(tag, "component" | "revolute") {
                spans.insert(key, site.clone());
            }
            if matches!(key, "__proto__" | "children") || !keys.insert(key) {
                return Err(format!("line {at}: invalid or duplicate {key}"));
            }
            let v = match &attr.value {
                None => "true".into(),
                Some(JSXAttributeValue::StringLiteral(s)) if !s.value.contains('&') => json!(s.value.as_str().ok_or("invalid string")?).to_string(),
                Some(JSXAttributeValue::ExpressionContainer(c)) => self
                    .attribute(tag, key, c.expression.as_expression().ok_or("empty attribute")?, &site)
                    .map_err(|why| format!("line {at} ({site}): {tag}.{key}: {why}"))?,
                _ => return Err(format!("line {at}: unsupported attribute {key}")),
            };
            fields.push(format!("{}:{v}", json!(key)));
        }
        let mut children = Vec::new();
        for c in &e.children {
            match c {
                JSXChild::Text(t) if t.value.trim().is_empty() => (),
                JSXChild::ExpressionContainer(c) if matches!(c.expression, JSXExpression::EmptyExpression(_)) => (),
                JSXChild::Element(child) => children.push(self.element(child, depth + 1)?),
                _ => return Err(format!("line {at}: expected nested elements")),
            }
        }
        fields.push(format!("children:[{}]", children.join(",")));
        let extra = if spans.is_empty() { String::new() } else { format!(",attributes:{}", json!(spans)) };
        Ok(format!("createElement({},{{{}}},undefined,{{fileName:'model.tsx',lineNumber:{at}{extra}}})", json!(tag), fields.join(",")))
    }
}
