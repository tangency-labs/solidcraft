//! SPIKE (code-backed designs): an index of a design's TypeScript source, made with oxc, that
//! maps the call sites QuickJS reports (line, column) back to source spans: the call, the literal
//! or name each argument is, the function a name is a parameter of, and the declaration a name
//! comes from. Write-back walks it from the call that made a feature out to the literal that
//! holds the value, and patches that literal's text.

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use oxc_syntax::operator::UnaryOperator;
use oxc_syntax::scope::ScopeFlags;

/// What one expression node is, as far as write-back cares.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Num(f64),
    Str(String),
    Ident(String),
    /// `obj.prop` with `obj` a plain name.
    Member(String, String),
    Other,
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub span: (u32, u32),
    pub kind: Kind,
    /// The key when this node is an object property's value.
    pub key: Option<String>,
    /// The argument index when this node is a call's argument (of the call `arg_of`).
    pub arg: Option<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub(crate) struct Call {
    pub span: (u32, u32),
    pub callee: (u32, u32),
    pub name: String,
    pub args: Vec<(u32, u32)>,
}

#[derive(Clone, Debug)]
pub(crate) struct Param {
    /// A plain parameter's name.
    pub name: Option<String>,
    /// A destructured parameter's `{key: local}` pairs.
    pub props: Vec<(String, String)>,
    pub default: Option<(u32, u32)>,
}

#[derive(Clone, Debug)]
pub(crate) struct Func {
    pub span: (u32, u32),
    pub params: Vec<Param>,
}

#[derive(Clone, Debug)]
pub(crate) struct Decl {
    pub name: String,
    pub span: (u32, u32),
    pub init: Option<(u32, u32)>,
}

#[derive(Default, Debug)]
pub(crate) struct Index {
    pub calls: Vec<Call>,
    pub nodes: Vec<Node>,
    pub funcs: Vec<Func>,
    pub decls: Vec<Decl>,
    pub refs: std::collections::HashMap<String, usize>,
    line_starts: Vec<u32>,
    pub len: u32,
}

fn sp(s: Span) -> (u32, u32) {
    (s.start, s.end)
}

struct Collect<'x> {
    ix: &'x mut Index,
    keys: std::collections::HashMap<(u32, u32), String>,
    args: std::collections::HashMap<(u32, u32), (usize, usize)>,
}

fn binding_name(p: &BindingPattern<'_>) -> Option<String> {
    match p {
        BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
        BindingPattern::AssignmentPattern(a) => binding_name(&a.left),
        _ => None,
    }
}

fn params_of(ps: &FormalParameters<'_>) -> Vec<Param> {
    ps.items
        .iter()
        .map(|p| {
            let mut props = Vec::new();
            if let BindingPattern::ObjectPattern(o) = &p.pattern {
                for bp in &o.properties {
                    if let (Some(k), Some(local)) = (bp.key.static_name(), binding_name(&bp.value)) {
                        props.push((k.display().to_string(), local));
                    }
                }
            }
            Param { name: binding_name(&p.pattern), props, default: p.initializer.as_ref().map(|e| sp(e.span())) }
        })
        .collect()
}

impl<'a, 'x> Visit<'a> for Collect<'x> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let name = match &it.callee {
            Expression::Identifier(i) => i.name.to_string(),
            Expression::StaticMemberExpression(m) => m.property.name.to_string(),
            _ => String::new(),
        };
        let ci = self.ix.calls.len();
        let args: Vec<(u32, u32)> = it.arguments.iter().map(|a| sp(a.span())).collect();
        for (i, a) in args.iter().enumerate() {
            self.args.insert(*a, (ci, i));
        }
        self.ix.calls.push(Call { span: sp(it.span), callee: sp(it.callee.span()), name, args });
        walk::walk_call_expression(self, it);
    }
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if let Some(k) = it.key.static_name() {
            self.keys.insert(sp(it.value.span()), k.display().to_string());
        }
        walk::walk_object_property(self, it);
    }
    fn visit_expression(&mut self, it: &Expression<'a>) {
        let kind = match it {
            Expression::NumericLiteral(n) => Kind::Num(n.value),
            Expression::StringLiteral(s) => Kind::Str(s.value.display().to_string()),
            Expression::Identifier(i) => Kind::Ident(i.name.to_string()),
            Expression::StaticMemberExpression(m) => match &m.object {
                Expression::Identifier(o) => Kind::Member(o.name.to_string(), m.property.name.to_string()),
                _ => Kind::Other,
            },
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => match &u.argument {
                Expression::NumericLiteral(n) => Kind::Num(-n.value),
                _ => Kind::Other,
            },
            _ => Kind::Other,
        };
        let s = sp(it.span());
        self.ix.nodes.push(Node { span: s, kind, key: self.keys.get(&s).cloned(), arg: self.args.get(&s).copied() });
        walk::walk_expression(self, it);
    }
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        *self.ix.refs.entry(it.name.to_string()).or_default() += 1;
    }
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        self.ix.funcs.push(Func { span: sp(it.span), params: params_of(&it.params) });
        walk::walk_function(self, it, flags);
    }
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.ix.funcs.push(Func { span: sp(it.span), params: params_of(&it.params) });
        walk::walk_arrow_function_expression(self, it);
    }
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(n) = binding_name(&it.id) {
            self.ix.decls.push(Decl { name: n, span: sp(it.span), init: it.init.as_ref().map(|e| sp(e.span())) });
        }
        walk::walk_variable_declarator(self, it);
    }
}

impl Index {
    pub(crate) fn build(src: &str) -> Result<Index, String> {
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::ts()).parse();
        if let Some(e) = ret.diagnostics.errors().next() {
            return Err(e.message.to_string());
        }
        let mut ix = Index { len: src.len() as u32, ..Default::default() };
        ix.line_starts.push(0);
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' {
                ix.line_starts.push(i as u32 + 1);
            }
        }
        let mut c = Collect { ix: &mut ix, keys: Default::default(), args: Default::default() };
        c.visit_program(&ret.program);
        Ok(ix)
    }

    /// The byte offset of a 1-based (line, column).
    pub(crate) fn offset(&self, line: u32, col: u32) -> u32 {
        let start = self.line_starts.get(line.saturating_sub(1) as usize).copied().unwrap_or(self.len);
        (start + col.saturating_sub(1)).min(self.len)
    }

    /// The 1-based line of a byte offset.
    pub(crate) fn line_of(&self, at: u32) -> u32 {
        match self.line_starts.binary_search(&at) {
            Ok(i) => i as u32 + 1,
            Err(i) => i as u32,
        }
    }

    /// The call a frame stands at: QuickJS gives the position of the call's callee (no
    /// arguments) or of an argument, so the call whose argument list or callee holds it; the
    /// called function's name settles nesting; else the innermost.
    pub(crate) fn call_at(&self, line: u32, col: u32, callee: &str) -> Option<usize> {
        let pos = self.offset(line, col);
        // QuickJS points at the callee's start, at the method name, or at the last argument.
        let mut found: Vec<usize> = (0..self.calls.len()).filter(|&i| self.calls[i].span.0 <= pos && pos < self.calls[i].span.1).collect();
        found.sort_by_key(|&i| self.calls[i].span.1 - self.calls[i].span.0);
        if !callee.is_empty()
            && let Some(&i) = found.iter().find(|&&i| self.calls[i].name == callee)
        {
            return Some(i);
        }
        // A call whose callee starts or ends (method name) here, else whose arguments hold it.
        let at_callee = |c: &Call| pos == c.callee.0 || (pos >= c.callee.0 && pos < c.callee.1 && !self.calls.iter().any(|d| d.span.0 <= pos && pos < d.span.1 && d.span.0 >= c.callee.0 && d.span.1 <= c.callee.1));
        if let Some(&i) = found.iter().find(|&&i| at_callee(&self.calls[i])) {
            return Some(i);
        }
        if let Some(&i) = found.iter().find(|&&i| pos >= self.calls[i].callee.1) {
            return Some(i);
        }
        found.first().copied()
    }

    /// Value nodes inside a call (its arguments and those of the calls chained into its callee).
    pub(crate) fn nodes_in(&self, call: usize) -> Vec<usize> {
        let c = &self.calls[call];
        (0..self.nodes.len())
            .filter(|&i| {
                let n = &self.nodes[i];
                n.span.0 >= c.span.0 && n.span.1 <= c.span.1 && !(n.span.0 >= c.callee.0 && n.span.1 <= c.callee.1 && self.nodes[i].arg.is_none())
            })
            .collect()
    }

    /// The node exactly at a span.
    pub(crate) fn node_at(&self, s: (u32, u32)) -> Option<usize> {
        self.nodes.iter().position(|n| n.span == s)
    }

    /// The innermost function holding `pos`.
    pub(crate) fn func_at(&self, pos: u32) -> Option<&Func> {
        self.funcs.iter().filter(|f| f.span.0 <= pos && pos < f.span.1).min_by_key(|f| f.span.1 - f.span.0)
    }

    /// The declaration of `name` visible at `pos` (the nearest one before it whose scope, by the
    /// innermost function around the declaration, also holds `pos`).
    pub(crate) fn decl_of(&self, name: &str, pos: u32) -> Option<&Decl> {
        self.decls
            .iter()
            .filter(|d| d.name == name)
            .filter(|d| match self.func_at(d.span.0) {
                Some(f) => f.span.0 <= pos && pos < f.span.1,
                None => true,
            })
            .max_by_key(|d| (self.func_at(d.span.0).map_or(0, |f| f.span.0), d.span.0))
    }
}
