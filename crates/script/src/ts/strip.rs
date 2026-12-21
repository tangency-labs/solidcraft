//! TypeScript to JavaScript by blanking, on oxc's parser. The source is parsed as TypeScript; every
//! TypeScript-only span (annotations, type declarations, `as`, `!`, generics, modifiers) is
//! overwritten with spaces, newlines kept, so every remaining token keeps its line and column and
//! no source map is needed. Syntax that can't be erased (enum, namespace, parameter properties,
//! `import =`, `<T>x` assertions) is refused, as Node's type stripping refuses it.
//!
//! From the code-mode evaluation's host (RFC #32260), where it gave Node 24's
//! `stripTypeScriptTypes` output on 276 of 276 real files and refused 31 of 31 correctly.

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use oxc_syntax::operator::{AssignmentOperator, BinaryOperator};
use oxc_syntax::scope::ScopeFlags;

struct Blanker<'s> {
    src: &'s str,
    /// Byte ranges to blank; `true` puts a `;` first (a removed statement or class member).
    cuts: Vec<(u32, u32, bool)>,
    refused: Option<(u32, String)>,
}

impl<'s> Blanker<'s> {
    fn cut(&mut self, s: Span) {
        self.cuts.push((s.start, s.end, false));
    }
    fn cut_stmt(&mut self, s: Span) {
        self.cuts.push((s.start, s.end, true));
    }
    fn refuse(&mut self, at: u32, what: &str) {
        if self.refused.is_none() {
            self.refused = Some((at, format!("{what} is not erasable TypeScript: write it as plain JavaScript")));
        }
    }
    /// `import` and `import()`: a script loads no module; what it can call is already global.
    fn refuse_modules(&mut self, at: u32) {
        if self.refused.is_none() {
            self.refused = Some((at, "a script can't import modules: every command and helper it can call is already a global".to_owned()));
        }
    }
    /// `**` and `**=` run the platform's `pow`, not the host's deterministic one that `Math.pow` is.
    fn refuse_pow(&mut self, at: u32) {
        if self.refused.is_none() {
            self.refused = Some((at, "`**` uses the platform's maths, which differ between machines: write Math.pow(a, b)".to_owned()));
        }
    }
    /// The words before `end` that are TypeScript modifiers (`public`, `readonly`, ...), from `start`.
    fn cut_modifiers(&mut self, start: u32, end: u32) {
        let Some(text) = self.src.get(start as usize..end as usize) else { return };
        let word_char = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        // Byte offsets of each word, whatever the separators' widths (U+3000 is three bytes).
        let mut words: Vec<(usize, usize)> = Vec::new();
        let mut from: Option<usize> = None;
        for (i, c) in text.char_indices() {
            match (word_char(c), from) {
                (true, None) => from = Some(i),
                (false, Some(f)) => {
                    words.push((f, i));
                    from = None;
                }
                _ => {}
            }
        }
        if let Some(f) = from {
            words.push((f, text.len()));
        }
        for (f, t) in words {
            if matches!(&text[f..t], "public" | "private" | "protected" | "readonly" | "override" | "declare" | "abstract") {
                self.cut(Span::new(start + f as u32, start + t as u32));
            }
        }
    }
    /// A `?` or `!` right before a type annotation (`x?: T`, `x!: T`).
    fn cut_mark_before(&mut self, at: u32) {
        let before = self.src[..at as usize].trim_end();
        if before.ends_with('?') || before.ends_with('!') {
            let p = before.len() as u32 - 1;
            self.cut(Span::new(p, p + 1));
        }
    }
    /// The text between two offsets, searched for `word`; its span.
    fn find(&self, from: u32, to: u32, word: &str) -> Option<Span> {
        let t = self.src.get(from as usize..to as usize)?;
        t.find(word).map(|i| Span::new(from + i as u32, from + (i + word.len()) as u32))
    }
    /// `export { type A, b }`: blank `type A` and its comma.
    fn cut_type_specifiers(&mut self, specifiers: &[ExportSpecifier<'_>]) {
        for x in specifiers {
            if x.export_kind.is_type() {
                let end = self.src[x.span.end as usize..].find(|c: char| !c.is_whitespace()).map(|i| x.span.end as usize + i);
                let end = match end {
                    Some(e) if self.src.as_bytes()[e] == b',' => e as u32 + 1,
                    _ => x.span.end,
                };
                self.cut(Span::new(x.span.start, end));
            }
        }
    }
}

impl<'a, 's> Visit<'a> for Blanker<'s> {
    fn visit_ts_type_annotation(&mut self, it: &TSTypeAnnotation<'a>) {
        self.cut_mark_before(it.span.start);
        self.cut(it.span);
    }
    fn visit_ts_type_parameter_declaration(&mut self, it: &TSTypeParameterDeclaration<'a>) {
        self.cut(it.span);
    }
    fn visit_ts_type_parameter_instantiation(&mut self, it: &TSTypeParameterInstantiation<'a>) {
        self.cut(it.span);
    }
    fn visit_ts_as_expression(&mut self, it: &TSAsExpression<'a>) {
        self.cut(Span::new(it.expression.span().end, it.span.end));
        self.visit_expression(&it.expression);
    }
    fn visit_ts_satisfies_expression(&mut self, it: &TSSatisfiesExpression<'a>) {
        self.cut(Span::new(it.expression.span().end, it.span.end));
        self.visit_expression(&it.expression);
    }
    fn visit_ts_non_null_expression(&mut self, it: &TSNonNullExpression<'a>) {
        self.cut(Span::new(it.span.end - 1, it.span.end));
        self.visit_expression(&it.expression);
    }
    fn visit_ts_instantiation_expression(&mut self, it: &TSInstantiationExpression<'a>) {
        self.cut(it.type_arguments.span);
        self.visit_expression(&it.expression);
    }
    fn visit_binary_expression(&mut self, it: &BinaryExpression<'a>) {
        if it.operator == BinaryOperator::Exponential {
            self.refuse_pow(it.span.start);
        }
        walk::walk_binary_expression(self, it);
    }
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if it.operator == AssignmentOperator::Exponential {
            self.refuse_pow(it.span.start);
        }
        walk::walk_assignment_expression(self, it);
    }
    fn visit_ts_type_assertion(&mut self, it: &TSTypeAssertion<'a>) {
        self.refuse(it.span.start, "a `<T>value` type assertion");
    }
    fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
        if it.declare { self.cut_stmt(it.span) } else { self.refuse(it.span.start, "an enum") }
    }
    fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
        self.cut_stmt(it.span);
    }
    fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
        self.cut_stmt(it.span);
    }
    fn visit_declaration(&mut self, it: &Declaration<'a>) {
        match it {
            Declaration::TSNamespaceDeclaration(d) if !d.declare => self.refuse(d.span.start, "a namespace"),
            Declaration::TSNamespaceDeclaration(d) => self.cut_stmt(d.span),
            Declaration::TSExternalModuleDeclaration(d) => self.cut_stmt(d.span),
            Declaration::TSGlobalDeclaration(d) => self.cut_stmt(d.span),
            Declaration::TSImportEqualsDeclaration(d) => self.refuse(d.span.start, "`import x = ...`"),
            Declaration::VariableDeclaration(d) if d.declare => self.cut_stmt(d.span),
            Declaration::FunctionDeclaration(f) if f.declare || f.body.is_none() => self.cut_stmt(f.span),
            Declaration::ClassDeclaration(c) if c.declare => self.cut_stmt(c.span),
            _ => walk::walk_declaration(self, it),
        }
    }
    fn visit_ts_export_assignment(&mut self, it: &TSExportAssignment<'a>) {
        self.refuse(it.span.start, "`export =`");
    }
    fn visit_statement(&mut self, it: &Statement<'a>) {
        match it {
            Statement::ImportDeclaration(d) if d.import_kind.is_type() => self.cut_stmt(d.span),
            Statement::ExportNamedDeclaration(d) if d.export_kind.is_type() => self.cut_stmt(d.span),
            Statement::ExportAllDeclaration(d) if d.export_kind.is_type() => self.cut_stmt(d.span),
            // `export type X = ...`, `export interface`, `export declare ...`: the whole statement.
            Statement::ExportFromDeclaration(d) if d.export_kind.is_type() => self.cut_stmt(d.span),
            Statement::ExportDeclaration(d)
                if (match &d.declaration {
                    Declaration::TSTypeAliasDeclaration(_) | Declaration::TSInterfaceDeclaration(_) => true,
                    Declaration::VariableDeclaration(v) => v.declare,
                    Declaration::FunctionDeclaration(f) => f.declare || f.body.is_none(),
                    Declaration::ClassDeclaration(c) => c.declare,
                    Declaration::TSEnumDeclaration(e) => e.declare,
                    Declaration::TSExternalModuleDeclaration(_) | Declaration::TSGlobalDeclaration(_) => true,
                    Declaration::TSNamespaceDeclaration(n) => n.declare,
                    _ => false,
                }) =>
            {
                self.cut_stmt(d.span)
            }
            _ => walk::walk_statement(self, it),
        }
    }
    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        self.refuse_modules(it.span.start);
    }
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        // A value import (a type-only one is removed before this): a script has no modules.
        let only_types = it.specifiers.as_ref().is_some_and(|list| {
            !list.is_empty() && list.iter().all(|s| matches!(s, ImportDeclarationSpecifier::ImportSpecifier(x) if x.import_kind.is_type()))
        });
        if !only_types {
            self.refuse_modules(it.span.start);
        }
        // `import { type A } from "a"` imports nothing at run time: the whole statement goes.
        self.cut_stmt(it.span);
        // `import { type A, b }`: blank `type A` and its comma.
        if let Some(list) = &it.specifiers {
            for s in list {
                if let ImportDeclarationSpecifier::ImportSpecifier(x) = s
                    && x.import_kind.is_type()
                {
                    let end = self.src[x.span.end as usize..].find(|c: char| !c.is_whitespace()).map(|i| x.span.end as usize + i);
                    let end = match end {
                        Some(e) if self.src.as_bytes()[e] == b',' => e as u32 + 1,
                        _ => x.span.end,
                    };
                    self.cut(Span::new(x.span.start, end));
                }
            }
        }
    }
    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        // `export { a } from "x"` loads "x" (a type-only one is removed before this).
        if it.specifiers.is_empty() || it.specifiers.iter().any(|s| !s.export_kind.is_type()) {
            self.refuse_modules(it.span.start);
        }
        // `export { type A } from "x"` names nothing at run time: the whole statement goes.
        self.cut_stmt(it.span);
    }
    fn visit_import_meta(&mut self, it: &ImportMeta) {
        // `import.meta` exists only in modules (`new.target` is fine).
        if self.refused.is_none() {
            self.refused = Some((
                it.span.start,
                "`import.meta` belongs to modules, and a script can't import modules: every command and helper it can call is already a global"
                    .to_owned(),
            ));
        }
    }
    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        // `export * from "x"`, `export * as ns from "x"` (`export type *` is removed before this).
        self.refuse_modules(it.span.start);
    }
    fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
        self.cut_type_specifiers(&it.specifiers);
        walk::walk_export_named_declaration(self, it);
    }
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let Some(t) = &it.this_param {
            // `this: T,` goes with its comma.
            let end = self.src[t.span.end as usize..].find(|c: char| !c.is_whitespace()).map(|i| t.span.end as usize + i);
            let end = match end {
                Some(e) if self.src.as_bytes()[e] == b',' => e as u32 + 1,
                _ => t.span.end,
            };
            self.cut(Span::new(t.span.start, end));
        }
        walk::walk_function(self, it, flags);
    }
    fn visit_ts_this_parameter(&mut self, _it: &TSThisParameter<'a>) {}
    fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
        if it.accessibility.is_some() || it.readonly || it.r#override {
            self.refuse(it.span.start, "a parameter property (`constructor(private x)`)");
        }
        if it.optional && it.type_annotation.is_none() {
            let end = it.pattern.span().end;
            if self.src.as_bytes().get(end as usize) == Some(&b'?') {
                self.cut(Span::new(end, end + 1));
            }
        }
        walk::walk_formal_parameter(self, it);
    }
    fn visit_class(&mut self, it: &Class<'a>) {
        if it.r#abstract
            && let Some(s) = self.find(it.span.start, it.span.end, "abstract")
        {
            self.cut(s);
        }
        if let (Some(first), Some(last)) = (it.implements.first(), it.implements.last()) {
            let from = it.heritage.as_ref().map_or(it.id.as_ref().map_or(it.span.start, |i| i.span.end), |h| h.span().end);
            let from = it.type_parameters.as_ref().map_or(from, |t| t.span.end.max(from));
            if let Some(k) = self.find(from, first.span.start, "implements") {
                self.cut(Span::new(k.start, last.span.end));
            }
        }
        walk::walk_class(self, it);
    }
    fn visit_class_element(&mut self, it: &ClassElement<'a>) {
        match it {
            ClassElement::TSIndexSignature(s) => self.cut_stmt(s.span),
            ClassElement::PropertyDefinition(p) if p.declare || p.r#type == PropertyDefinitionType::TSAbstractPropertyDefinition => {
                self.cut_stmt(p.span)
            }
            ClassElement::MethodDefinition(m) if m.r#type == MethodDefinitionType::TSAbstractMethodDefinition || m.value.body.is_none() => {
                self.cut_stmt(m.span)
            }
            ClassElement::PropertyDefinition(p) => {
                self.cut_modifiers(p.span.start, p.key.span().start);
                if p.optional && p.type_annotation.is_none() {
                    let end = p.key.span().end;
                    if self.src.as_bytes().get(end as usize) == Some(&b'?') {
                        self.cut(Span::new(end, end + 1));
                    }
                }
                walk::walk_class_element(self, it);
            }
            ClassElement::MethodDefinition(m) => {
                self.cut_modifiers(m.span.start, m.key.span().start);
                if m.optional {
                    let end = m.key.span().end;
                    if self.src.as_bytes().get(end as usize) == Some(&b'?') {
                        self.cut(Span::new(end, end + 1));
                    }
                }
                walk::walk_class_element(self, it);
            }
            ClassElement::AccessorProperty(a) => {
                self.cut_modifiers(a.span.start, a.key.span().start);
                walk::walk_class_element(self, it);
            }
            _ => walk::walk_class_element(self, it),
        }
    }
}

/// Where and why a source can't be stripped: a line and column (from 1) and a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StripError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// TypeScript to JavaScript, every kept token at its own line and column.
pub fn strip(source: &str) -> Result<String, StripError> {
    nesting(source)?;
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, source, SourceType::ts()).parse();
    if let Some(e) = ret.diagnostics.errors().next() {
        let at = e.labels.first().map_or(0, |l| l.offset() as usize);
        let (line, column) = line_col(source, at);
        return Err(StripError { line, column, message: e.message.to_string() });
    }
    let mut b = Blanker { src: source, cuts: Vec::new(), refused: None };
    b.visit_program(&ret.program);
    if let Some((at, m)) = b.refused {
        let (line, column) = line_col(source, at as usize);
        return Err(StripError { line, column, message: m });
    }
    let mut out = source.as_bytes().to_vec();
    let mut cuts = b.cuts;
    cuts.sort_unstable();
    let mut done = 0usize;
    for (s, e, stmt) in cuts {
        let (s, e) = (s as usize, (e as usize).min(out.len()));
        if e <= done {
            continue; // inside a cut already made
        }
        let s = s.max(done);
        blank(&mut out, source, s, e);
        // A removed statement keeps its `;`, on a byte that was ASCII (a multibyte character's
        // blank is more than one byte, and one of them alone is not UTF-8).
        if stmt && let Some(at) = (s..e).find(|&i| source.as_bytes().get(i).is_some_and(|b| b.is_ascii() && *b != b'\n' && *b != b'\r')) {
            out[at] = b';';
        }
        done = done.max(e);
    }
    String::from_utf8(out).map_err(|_| StripError { line: 1, column: 1, message: "the stripped text is not UTF-8".to_owned() })
}

/// The deepest brackets a source may nest. The parser recurses once per level, on the caller's
/// stack, so a hostile source of thousands of `(` could overflow it.
pub const MAX_NESTING: usize = 256;

/// Refuse sources nested deeper than [`MAX_NESTING`] before parsing. Brackets in strings and
/// comments count too, so this can only refuse early, never let a deeper one through.
pub(super) fn nesting(source: &str) -> Result<(), StripError> {
    let mut depth = 0usize;
    for (i, b) in source.bytes().enumerate() {
        match b {
            b'(' | b'[' | b'{' => {
                depth += 1;
                if depth > MAX_NESTING {
                    let (line, column) = line_col(source, i);
                    return Err(StripError {
                        line,
                        column,
                        message: format!("brackets nest more than {MAX_NESTING} deep here: split the expression up"),
                    });
                }
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// Line and column (from 1) of byte `at`: LF, CR, CRLF, U+2028 and U+2029 end a line, as in
/// ECMAScript; the column counts bytes from the line's start.
pub(super) fn line_col(source: &str, at: usize) -> (usize, usize) {
    let at = at.min(source.len());
    let (mut line, mut start) = (1, 0);
    let mut chars = source[..at].char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let end = match c {
            '\r' if chars.peek().is_some_and(|&(_, n)| n == '\n') => continue,
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => i + c.len_utf8(),
            _ => continue,
        };
        line += 1;
        start = end;
    }
    (line, at - start + 1)
}

/// Blank `src[s..e]` into `out` keeping both byte and UTF-16 offsets, as Node's stripper does: a
/// 1-byte character becomes a space, 2 bytes U+00A0, 3 bytes U+2002, 4 bytes a space and U+FEFF;
/// line breaks stay.
fn blank(out: &mut [u8], src: &str, s: usize, e: usize) {
    let Some(text) = src.get(s..e) else { return };
    let mut at = s;
    for c in text.chars() {
        let n = c.len_utf8();
        let fill: &[u8] = match (c, n) {
            ('\n' | '\r' | '\u{2028}' | '\u{2029}', _) => &[],
            (_, 1) => b" ",
            (_, 2) => "\u{a0}".as_bytes(),
            (_, 3) => "\u{2002}".as_bytes(),
            _ => " \u{feff}".as_bytes(),
        };
        if !fill.is_empty() {
            out[at..at + n].copy_from_slice(fill);
        }
        at += n;
    }
}
