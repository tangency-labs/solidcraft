//! Static AST inspection for TypeScript scripts: extracts every SolidCraft command call site
//! (dotted global calls such as `solid.box({...})` and `cmd("solid.box", {...})`) together with
//! its 1-based line and column and any statically written object-literal parameter keys.
//!
//! Runs after [`super::strip::strip`], so syntax errors and non-erasable TypeScript are refused
//! first at their exact source location. Local bindings (`const`, `let`, `var`, parameters,
//! functions, classes) are tracked per scope so method calls on script variables (`faces.filter`)
//! are never mistaken for engine commands.

use std::collections::HashSet;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::scope::ScopeFlags;

use super::strip::{StripError, line_col, strip};

/// One statically written key inside a command call's parameter object literal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgKey {
    pub key: String,
    pub line: usize,
    pub column: usize,
}

/// One SolidCraft command invocation found in a TypeScript script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallSite {
    pub command: String,
    pub line: usize,
    pub column: usize,
    pub via_cmd: bool,
    pub arg_keys: Option<Vec<ArgKey>>,
    pub arg_count: usize,
}

/// Standard ECMAScript globals and runtime helpers whose member calls are never engine commands.
const JS_GLOBALS: &[&str] = &[
    "Array",
    "ArrayBuffer",
    "BigInt",
    "Boolean",
    "DataView",
    "Date",
    "Error",
    "EvalError",
    "Float32Array",
    "Float64Array",
    "Function",
    "Int8Array",
    "Int16Array",
    "Int32Array",
    "Intl",
    "JSON",
    "Map",
    "Math",
    "Number",
    "Object",
    "Promise",
    "Proxy",
    "RangeError",
    "ReferenceError",
    "Reflect",
    "RegExp",
    "Set",
    "String",
    "Symbol",
    "SyntaxError",
    "TypeError",
    "URIError",
    "Uint8Array",
    "Uint8ClampedArray",
    "Uint16Array",
    "Uint32Array",
    "WeakMap",
    "WeakSet",
    "arguments",
    "console",
    "globalThis",
];

/// Validate erasable TypeScript syntax and extract all engine command call sites in source order.
pub fn inspect_calls(source: &str) -> Result<Vec<CallSite>, StripError> {
    // Strip validates nesting depth, syntax, non-erasable TypeScript, imports and `**`.
    // Parsing the stripped source keeps ambient `declare` bindings from shadowing command globals
    // while preserving original line/column offsets.
    let stripped = strip(source)?;
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, &stripped, SourceType::ts()).parse();
    if let Some(error) = parsed.diagnostics.errors().next() {
        let at = error.labels.first().map_or(0, |l| l.offset() as usize);
        let (line, column) = line_col(&stripped, at);
        return Err(StripError { line, column, message: error.message.to_string() });
    }
    let mut visitor = CallInspector { source: &stripped, scopes: vec![HashSet::new()], fn_scopes: vec![0], in_var_decl: false, calls: Vec::new() };
    visitor.visit_program(&parsed.program);
    Ok(visitor.calls)
}

struct CallInspector<'s> {
    source: &'s str,
    scopes: Vec<HashSet<String>>,
    /// Stack of indices into `scopes` representing program/function scopes where `var` hoists.
    fn_scopes: Vec<usize>,
    /// Whether the enclosing `VariableDeclaration` being walked is `var`.
    in_var_decl: bool,
    calls: Vec<CallSite>,
}

impl<'s> CallInspector<'s> {
    fn push_scope(&mut self) {
        self.scopes.push(HashSet::new());
    }

    fn push_fn_scope(&mut self) {
        let idx = self.scopes.len();
        self.scopes.push(HashSet::new());
        self.fn_scopes.push(idx);
    }

    fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn pop_fn_scope(&mut self) {
        if self.fn_scopes.len() > 1 {
            self.fn_scopes.pop();
        }
        self.pop_scope();
    }

    fn declare(&mut self, name: &str) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_owned());
        }
    }

    fn declare_var(&mut self, name: &str) {
        let idx = self.fn_scopes.last().copied().unwrap_or(0);
        if let Some(scope) = self.scopes.get_mut(idx) {
            scope.insert(name.to_owned());
        }
    }

    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|scope| scope.contains(name))
    }

    fn collect_binding(&mut self, pattern: &BindingPattern<'_>, is_var: bool) {
        match pattern {
            BindingPattern::BindingIdentifier(id) => {
                if is_var {
                    self.declare_var(id.name.as_str());
                } else {
                    self.declare(id.name.as_str());
                }
            }
            BindingPattern::ObjectPattern(obj) => {
                for prop in &obj.properties {
                    self.collect_binding(&prop.value, is_var);
                }
                if let Some(rest) = &obj.rest {
                    self.collect_binding(&rest.argument, is_var);
                }
            }
            BindingPattern::ArrayPattern(arr) => {
                for item in arr.elements.iter().flatten() {
                    self.collect_binding(item, is_var);
                }
                if let Some(rest) = &arr.rest {
                    self.collect_binding(&rest.argument, is_var);
                }
            }
            BindingPattern::AssignmentPattern(assign) => {
                self.collect_binding(&assign.left, is_var);
            }
        }
    }

    fn collect_hoisted_decls(&mut self, stmts: &[Statement<'_>]) {
        for stmt in stmts {
            match stmt {
                Statement::FunctionDeclaration(f) => {
                    if let Some(id) = &f.id {
                        self.declare(id.name.as_str());
                    }
                }
                Statement::ClassDeclaration(c) => {
                    if let Some(id) = &c.id {
                        self.declare(id.name.as_str());
                    }
                }
                Statement::VariableDeclaration(v) => {
                    let is_var = v.kind == VariableDeclarationKind::Var;
                    for decl in &v.declarations {
                        self.collect_binding(&decl.id, is_var);
                    }
                }
                _ => {}
            }
        }
    }

    fn extract_object_keys(&self, arg: Option<&Argument<'_>>) -> Option<Vec<ArgKey>> {
        let Expression::ObjectExpression(obj) = arg?.as_expression()? else {
            return None;
        };
        let mut keys = Vec::new();
        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                continue;
            };
            let (name, span) = match &p.key {
                PropertyKey::StaticIdentifier(id) => (id.name.as_str().to_owned(), id.span),
                PropertyKey::StringLiteral(lit) => match lit.value.as_str() {
                    Some(s) => (s.to_owned(), lit.span),
                    None => continue,
                },
                _ => continue,
            };
            let (line, column) = line_col(self.source, span.start as usize);
            keys.push(ArgKey { key: name, line, column });
        }
        Some(keys)
    }

    fn dotted_path<'a>(&self, expr: &'a Expression<'a>) -> Option<(&'a str, Vec<&'a str>)> {
        let mut parts = Vec::new();
        let mut cur = expr;
        loop {
            match cur {
                Expression::StaticMemberExpression(mem) => {
                    parts.push(mem.property.name.as_str());
                    cur = &mem.object;
                }
                Expression::Identifier(id) => {
                    if parts.is_empty() {
                        return None;
                    }
                    let root = id.name.as_str();
                    parts.push(root);
                    parts.reverse();
                    return Some((root, parts));
                }
                _ => return None,
            }
        }
    }
}

impl<'a, 's> Visit<'a> for CallInspector<'s> {
    fn visit_program(&mut self, it: &Program<'a>) {
        self.collect_hoisted_decls(&it.body);
        walk::walk_program(self, it);
    }

    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        self.push_scope();
        self.collect_hoisted_decls(&it.body);
        walk::walk_block_statement(self, it);
        self.pop_scope();
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        self.push_fn_scope();
        if let Some(id) = &it.id {
            self.declare(id.name.as_str());
        }
        for param in &it.params.items {
            self.collect_binding(&param.pattern, false);
        }
        if let Some(rest) = &it.params.rest {
            self.collect_binding(&rest.rest.argument, false);
        }
        walk::walk_function(self, it, flags);
        self.pop_fn_scope();
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.push_fn_scope();
        for param in &it.params.items {
            self.collect_binding(&param.pattern, false);
        }
        if let Some(rest) = &it.params.rest {
            self.collect_binding(&rest.rest.argument, false);
        }
        walk::walk_arrow_function_expression(self, it);
        self.pop_fn_scope();
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        self.push_scope();
        if let Some(ForStatementInit::VariableDeclaration(v)) = &it.init {
            let is_var = v.kind == VariableDeclarationKind::Var;
            for decl in &v.declarations {
                self.collect_binding(&decl.id, is_var);
            }
        }
        walk::walk_for_statement(self, it);
        self.pop_scope();
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.push_scope();
        if let ForStatementLeft::VariableDeclaration(v) = &it.left {
            let is_var = v.kind == VariableDeclarationKind::Var;
            for decl in &v.declarations {
                self.collect_binding(&decl.id, is_var);
            }
        }
        walk::walk_for_in_statement(self, it);
        self.pop_scope();
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.push_scope();
        if let ForStatementLeft::VariableDeclaration(v) = &it.left {
            let is_var = v.kind == VariableDeclarationKind::Var;
            for decl in &v.declarations {
                self.collect_binding(&decl.id, is_var);
            }
        }
        walk::walk_for_of_statement(self, it);
        self.pop_scope();
    }

    fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
        self.push_scope();
        if let Some(param) = &it.param {
            self.collect_binding(&param.pattern, false);
        }
        walk::walk_catch_clause(self, it);
        self.pop_scope();
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        let prev = self.in_var_decl;
        self.in_var_decl = it.kind == VariableDeclarationKind::Var;
        walk::walk_variable_declaration(self, it);
        self.in_var_decl = prev;
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(init) = &it.init {
            self.visit_expression(init);
        }
        self.visit_binding_pattern(&it.id);
        self.collect_binding(&it.id, self.in_var_decl);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let (line, column) = line_col(self.source, it.callee.span().start as usize);
        if let Expression::Identifier(id) = &it.callee
            && id.name.as_str() == "cmd"
            && !self.is_local("cmd")
        {
            if let Some(Expression::StringLiteral(cmd_lit)) = it.arguments.first().and_then(Argument::as_expression)
                && let Some(command) = cmd_lit.value.as_str()
            {
                let arg_keys = self.extract_object_keys(it.arguments.get(1));
                self.calls.push(CallSite { command: command.to_owned(), line, column, via_cmd: true, arg_keys, arg_count: it.arguments.len() });
            }
        } else if let Some((root, parts)) = self.dotted_path(&it.callee)
            && !self.is_local(root)
            && !JS_GLOBALS.contains(&root)
        {
            let arg_keys = self.extract_object_keys(it.arguments.first());
            self.calls.push(CallSite { command: parts.join("."), line, column, via_cmd: false, arg_keys, arg_count: it.arguments.len() });
        }
        walk::walk_call_expression(self, it);
    }
}
