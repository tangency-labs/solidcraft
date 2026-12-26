//! SolidScript v1 and Partdown 3 source reader. Keep the original source alongside SourceFile.
//! Ranges address that exact string, including any CRLFs and UTF-8 comments.
//! Editing, reference resolution and bounded point previews operate on the source. No geometry kernel is linked.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use std::collections::HashSet;
use std::fmt;
use std::ops::Range;

pub mod edit;
mod expr;
pub mod generator;
mod lexer;
pub mod links;
mod offset;
pub mod plan;
pub mod rename;
mod statements;
mod syntax;

pub use expr::{Argument, Expr, ExprId, ExprKind};
use lexer::{Token, lex};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    SolidScript1,
    Partdown3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub dialect: Dialect,
    pub definitions: Vec<Definition>,
    /// All expression IDs in this file index this arena.
    pub expressions: Vec<Expr>,
}

impl SourceFile {
    pub fn has_stubs(&self) -> bool {
        self.definitions.iter().any(|d| matches!(d.kind, DefinitionKind::Stub(_)))
    }
}

/// Compatibility view for callers that require exactly one part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub name: String,
    pub items: Vec<Item>,
    pub expressions: Vec<Expr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefinitionKind {
    Part,
    Assembly,
    Sketch,
    Drawing,
    Stub(StubKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StubKind {
    Feature,
    Query,
    Job,
    Study,
    Scene,
    Setup,
    Interface,
    Field,
}

impl StubKind {
    fn keyword(s: &str) -> Option<Self> {
        Some(match s {
            "feature" => Self::Feature,
            "query" => Self::Query,
            "job" => Self::Job,
            "study" => Self::Study,
            "scene" => Self::Scene,
            "setup" => Self::Setup,
            "interface" => Self::Interface,
            "field" => Self::Field,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub kind: DefinitionKind,
    pub name: String,
    /// The definition name alone, excluding its keyword and any trivia.
    pub name_span: Range<usize>,
    pub span: Range<usize>,
    /// Exact source between braces, including trivia and any unsupported syntax.
    pub body: Range<usize>,
    /// Plane after 'on' or target after 'of'.
    pub subject: Option<ExprId>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewPlacement {
    At,
    Above,
    Below,
    Beside,
    LeftOf,
    RightOf,
    From,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Param,
    Let,
    Feature,
    Entity,
    Occurrence,
    Check,
    Require,
    Sketch,
    Constraint,
    Keep,
    Pattern,
    Config,
    Override,
    InstanceOverride,
    Frame,
    Datum,
    Tolerance,
    Physics,
    Fit,
    Close,
    Arm,
    Suppress,
    Output,
    Material,
    Appearance,
    Use,
    Ground,
    Joint,
    Mate,
    Relation,
    Pose,
    Standard,
    Sheet,
    View { placement: ViewPlacement, at: bool, scale: bool },
    Section { at: bool, scale: bool },
    Detail { at: bool, scale: bool },
    Dimension { tolerance: bool, at: bool },
    Note,
    Bom,
    Annotation,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parameter {
    pub kind: Option<String>,
    /// Inclusive range expression. The upper endpoint carries the unit.
    pub range: Option<ExprId>,
    pub label: Option<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub parameter: Option<Parameter>,
    pub kind: Kind,
    /// Empty for statements without a binding.
    pub name: String,
    /// The name alone, including a label or short override target when present.
    pub name_span: Option<Range<usize>>,
    /// Complete statement, excluding trailing separator and outer trivia.
    pub span: Range<usize>,
    /// Expression or payload, excluding leading and trailing trivia.
    pub rhs: Range<usize>,
    /// Expression roots in source order, excluding child statements.
    pub values: Vec<ExprId>,
    pub children: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub column: usize,
    pub message: &'static str,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for Error {}

fn at(source: &str, offset: usize, message: &'static str) -> Error {
    let before = source.get(..offset).unwrap_or_default();
    let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(1, |s| s.chars().count() + 1);
    Error { line, column, message }
}

fn digit(c: char) -> bool {
    c.is_ascii_digit()
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn sign(c: char) -> bool {
    matches!(c, '+' | '-')
}

fn digits(s: &str) -> Option<&str> {
    let tail = s.trim_start_matches(digit);
    (tail.len() < s.len()).then_some(tail)
}

// Return borrowed slices for the number, optional unit and unused suffix.
// Only ASCII prefixes are removed, so all split points are UTF-8 boundaries.
fn quantity_prefix(s: &str) -> Option<(&str, &str, &str)> {
    let mut tail = digits(s.strip_prefix(sign).unwrap_or(s))?;
    if !tail.starts_with("..")
        && let Some(fraction) = tail.strip_prefix('.')
    {
        tail = digits(fraction)?;
    }
    if let Some(exponent) = tail.strip_prefix(['e', 'E']) {
        tail = digits(exponent.strip_prefix(sign).unwrap_or(exponent))?;
    }
    let number = s.get(..s.len() - tail.len())?;
    let suffix = tail.trim_start_matches([' ', '\t']);
    let rest = suffix.trim_start_matches(word_char);
    let unit = suffix.get(..suffix.len() - rest.len())?;
    match unit {
        "" => Some((number, "", tail)),
        "mm" | "mm2" | "mm3" | "cm" | "m" | "in" | "inch" | "ft" | "deg" | "rad" | "g" | "kg" => Some((number, unit, rest)),
        // A following keyword (e.g. "at" in a dimension) is a separate token.
        _ if suffix.len() < tail.len() => Some((number, "", tail)),
        _ => None,
    }
}

/// Recognize one signed literal, returning its exact number and unit spelling.
/// The unit is empty for a scalar. Whitespace is allowed only before a unit.
pub fn split_quantity(value: &str) -> Option<(&str, &str)> {
    let (number, unit, rest) = quantity_prefix(value)?;
    rest.is_empty().then_some((number, unit))
}

// Collected only by the explicit upgrader. Old numbers never enter the AST.
#[derive(Default)]
struct LegacyIds {
    enabled: bool,
    seen: HashSet<u64>,
    remove: Vec<Range<usize>>,
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token<'a>>,
    pos: usize,
    end: usize,
    expressions: Vec<Expr>,
    legacy: LegacyIds,
    pd: bool,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Result<Self, Error> {
        if source.len() > MAX_BYTES {
            return Err(at(source, 0, "source exceeds 1 MiB"));
        }
        Ok(Self { source, tokens: lex(source)?, pos: 0, end: 0, expressions: Vec::new(), legacy: LegacyIds::default(), pd: false })
    }

    fn token(&self) -> Token<'a> {
        self.tokens.get(self.pos).copied().unwrap_or(Token { text: "", start: self.source.len() })
    }

    fn peek(&self) -> &'a str {
        self.token().text
    }

    fn error(&self, message: &'static str) -> Error {
        at(self.source, self.token().start, message)
    }

    fn advance(&mut self) {
        let token = self.token();
        self.end = token.start + token.text.len();
        self.pos += 1;
    }

    fn take(&mut self, text: &str) -> bool {
        if self.peek() != text {
            return false;
        }
        self.advance();
        true
    }

    fn need(&mut self, text: &str, message: &'static str) -> Result<(), Error> {
        self.take(text).then_some(()).ok_or_else(|| self.error(message))
    }

    fn lines(&mut self) {
        while self.take("\n") {}
    }

    fn name(&mut self) -> Result<&'a str, Error> {
        let s = self.peek();
        if !s.starts_with(word_char) || s.starts_with(digit) {
            return Err(self.error("expected identifier"));
        }
        match s {
            "solidscript" | "part" | "assembly" | "drawing" | "sketch" | "true" | "false" | "param" | "let" | "check" | "require" | "fn"
            | "function" | "for" | "while" | "loop" | "if" | "else" | "return" | "break" | "continue" | "var" | "match" | "do" | "switch"
            | "eval" => Err(self.error("reserved word")),
            _ => {
                self.advance();
                Ok(s)
            }
        }
    }

    fn labeled(&self) -> bool {
        self.tokens.get(self.pos + 1).is_some_and(|t| t.text == ":")
    }

    fn legacy_id(&mut self) -> Result<(), Error> {
        let start = self.token().start;
        let first = self.pos;
        if !self.legacy.enabled {
            return Err(self.error("use a scoped name instead of @id. Run 'solidscript-lab upgrade FILE' to preview a migration"));
        }
        self.advance();
        self.need("id", "expected id after '@'")?;
        self.need("(", "expected '(' after id")?;
        let id = self.peek().parse::<u64>().ok().filter(|n| *n > 0).ok_or_else(|| self.error("expected positive integer id"))?;
        self.advance();
        self.need(")", "expected ')' after id")?;
        let next = self.token().start;
        if !self.legacy.seen.insert(id) {
            return Err(at(self.source, start, "duplicate id in definition"));
        }
        // The lexer skips comments and line breaks within parentheses. Preserve
        // all of them by deleting only tokens in a multiline annotation.
        let span = self.source.get(start..self.end).ok_or_else(|| at(self.source, start, "invalid annotation span"))?;
        if span.contains(['\n', '\r']) {
            let tokens = self.tokens.get(first..self.pos).ok_or_else(|| at(self.source, start, "invalid annotation tokens"))?;
            self.legacy.remove.extend(tokens.iter().map(|t| t.start..t.start + t.text.len()));
        } else {
            self.legacy.remove.push(start..next);
        }
        Ok(())
    }

    fn signature(&mut self) -> Result<(), Error> {
        self.need("(", "expected '(' before inputs")?;
        let mut names = HashSet::new();
        while !self.take(")") {
            let start = self.token().start;
            if !names.insert(self.name()?) {
                return Err(at(self.source, start, "duplicate input"));
            }
            self.need(":", "expected ':' before input type")?;
            self.name()?;
            if self.take(")") {
                break;
            }
            self.need(",", "expected ',' or ')'")?;
        }
        self.need("->", "expected '->' and return type")?;
        self.name()?;
        Ok(())
    }

    fn definition(&mut self) -> Result<Definition, Error> {
        use statements::Scope;
        let start = self.token().start;
        let kind = match self.peek() {
            "part" => DefinitionKind::Part,
            "assembly" => DefinitionKind::Assembly,
            "drawing" => DefinitionKind::Drawing,
            "sketch" => DefinitionKind::Sketch,
            keyword => DefinitionKind::Stub(StubKind::keyword(keyword).ok_or_else(|| self.error("expected a definition"))?),
        };
        self.advance();
        let name_start = self.token().start;
        let (name, name_span) = if self.pd {
            if !matches!(kind, DefinitionKind::Part | DefinitionKind::Assembly) {
                return Err(self.error("Partdown 3 needs a part or assembly"));
            }
            let label = self
                .peek()
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .filter(|s| !s.is_empty())
                .ok_or_else(|| self.error("expected a quoted title"))?;
            self.advance();
            (label.to_owned(), name_start + 1..self.end - 1)
        } else {
            (self.name()?.to_owned(), name_start..self.end)
        };
        self.legacy.seen.clear();
        let mut subject = None;
        let scope = match kind {
            DefinitionKind::Part => Scope::Part,
            DefinitionKind::Assembly => Scope::Assembly,
            DefinitionKind::Drawing => {
                self.need("of", "expected 'of' and drawing target")?;
                subject = Some(self.reference()?);
                Scope::Drawing
            }
            DefinitionKind::Sketch => {
                if self.take("on") {
                    subject = Some(self.expression()?);
                }
                Scope::Sketch
            }
            DefinitionKind::Stub(profile) => {
                match profile {
                    StubKind::Feature | StubKind::Query => self.signature()?,
                    StubKind::Study | StubKind::Setup => {
                        self.need("of", "expected 'of' and target")?;
                        subject = Some(self.reference()?);
                    }
                    _ if self.take("of") => subject = Some(self.reference()?),
                    _ => {}
                }
                let block = self.token();
                if !block.text.starts_with('{') || !block.text.ends_with('}') {
                    return Err(self.error("expected a reserved block"));
                }
                self.advance();
                return Ok(Definition {
                    kind,
                    name,
                    name_span,
                    span: start..self.end,
                    body: block.start + 1..self.end - 1,
                    subject,
                    items: Vec::new(),
                });
            }
        };
        let body_start = self.token().start + 1;
        let items = self.block(scope)?;
        Ok(Definition { kind, name, name_span, span: start..self.end, body: body_start..self.end - 1, subject, items })
    }

    fn file(&mut self) -> Result<SourceFile, Error> {
        self.lines();
        self.pd = self.take("partdown");
        if self.pd {
            self.need("3", "expected Partdown version 3")?;
        } else {
            self.need("solidscript", "expected solidscript header")?;
            self.need("1", "expected version 1")?;
            self.take(";");
        }
        self.need("\n", "expected newline after version")?;
        self.lines();
        let mut definitions = Vec::new();
        let mut names = HashSet::new();
        loop {
            if self.pd && !definitions.is_empty() {
                return Err(self.error("Partdown 3 files have one definition"));
            }
            let def = self.definition()?;
            if !names.insert(def.name.clone()) {
                return Err(at(self.source, def.span.start, "duplicate definition"));
            }
            definitions.push(def);
            if !self.take(";") && !matches!(self.peek(), "" | "\n") {
                return Err(self.error("expected definition boundary"));
            }
            self.lines();
            if self.peek().is_empty() {
                let dialect = if self.pd { Dialect::Partdown3 } else { Dialect::SolidScript1 };
                let file = SourceFile { dialect, definitions, expressions: std::mem::take(&mut self.expressions) };
                syntax::validate(self.source, &file)?;

                return Ok(file);
            }
        }
    }
}

/// Parse definitions and preserve explicitly reserved blocks. A caller requiring
/// a fully understood design must check SourceFile::has_stubs before proceeding.
pub fn parse_file(source: &str) -> Result<SourceFile, Error> {
    Parser::new(source)?.file()
}

/// Remove only well-formed, formerly valid statement annotations. Return a
/// new source snapshot and leave strings, comments and opaque bodies alone.
/// The legacy prototype never persisted a mapping from these IDs to native IDs.
pub fn upgrade_legacy_ids(source: &str) -> Result<String, Error> {
    let ranges = {
        let mut parser = Parser::new(source)?;
        parser.legacy.enabled = true;
        parser.file()?;
        parser.legacy.remove
    };
    if ranges.is_empty() {
        return Ok(source.to_owned());
    }
    let mut result = String::with_capacity(source.len());
    let mut cursor = 0;
    for range in ranges {
        result.push_str(source.get(cursor..range.start).ok_or_else(|| at(source, cursor, "invalid annotation span"))?);
        cursor = range.end;
    }
    result.push_str(source.get(cursor..).ok_or_else(|| at(source, cursor, "invalid annotation span"))?);
    parse_file(&result)?;
    Ok(result)
}

/// Parse exactly one part. Use parse_file for a whole design.
pub fn parse(source: &str) -> Result<Document, Error> {
    let mut file = parse_file(source)?;
    let part = file
        .definitions
        .pop()
        .filter(|d| d.kind == DefinitionKind::Part && file.definitions.is_empty())
        .ok_or_else(|| at(source, 0, "expected a single part"))?;
    Ok(Document { name: part.name, items: part.items, expressions: file.expressions })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(body: &str) -> String {
        format!("solidscript 1\npart Rail {{\n{body}\n}}")
    }

    #[test]
    fn ranges_preserve_original_bytes() -> Result<(), Error> {
        let call = "hole(stock.top, // Ø\r\n at: linear(count: qty, center: [0mm, 0mm]))";
        let src = format!(
            "// 日本語\r\nsolidscript 1\r\npart Rail {{\r\n\
             param span = -120.5 mm  ; // length\r\n\
             let half = span / 2\r\n\
             stock = box(span, 36mm, 8mm)\r\n\
             ports = {call}   // holes\r\n\
             require land: edge_margin(ports, stock) >= 7mm\r\n\
             require span != 0mm\r\n}}"
        );
        let doc = parse(&src)?;
        assert_eq!(doc.name, "Rail");
        let actual: Vec<_> =
            doc.items.iter().map(|item| (item.kind, item.name.as_str(), item.name_span.clone().map(|s| &src[s]), &src[item.rhs.clone()])).collect();
        assert_eq!(
            actual,
            [
                (Kind::Param, "span", Some("span"), "-120.5 mm"),
                (Kind::Let, "half", Some("half"), "span / 2"),
                (Kind::Feature, "stock", Some("stock"), "box(span, 36mm, 8mm)"),
                (Kind::Feature, "ports", Some("ports"), call),
                (Kind::Require, "land", Some("land"), "edge_margin(ports, stock) >= 7mm"),
                (Kind::Require, "", None, "span != 0mm"),
            ]
        );
        Ok(())
    }

    #[test]
    fn names_are_scoped_and_preserve_exact_spans() -> Result<(), Error> {
        let source = r#"// Ø
solidscript 1
part Rail {
    param width = 20mm
    sketch left on XY { rim = circle(width) }
    sketch right on XY { rim = circle(width) }
    config Alternate { width = 11mm }
}
assembly Set {
    rail = Rail(width // same spelling as the input
                  : 40mm)
    ground rail
}
drawing Print of Set {
    sheet First = A4 { view front at [0mm,0mm] }
    sheet Second = A4 { view front at [0mm,0mm] }
}
study Test of Rail { this is opaque }
"#;
        fn check_spans(src: &str, items: &[Item]) {
            for item in items {
                let name = item.name_span.clone().map(|range| &src[range]);
                assert_eq!(name, (!item.name.is_empty()).then_some(item.name.as_str()));
                check_spans(src, &item.children);
            }
        }
        let parsed = parse_file(source)?;
        for def in &parsed.definitions {
            assert_eq!(&source[def.name_span.clone()], def.name);
            check_spans(source, &def.items);
        }
        let root = parsed.definitions[1].items[0].values[0];
        let ExprKind::Call { args, .. } = &parsed.expressions[root].kind else { panic!("expected a call") };
        assert_eq!(&source[args[0].label_span.clone().unwrap()], "width");
        for conflict in [
            source.replace("sketch right", "sketch left"),
            source.replace("width = 11mm", "width = 11mm; width = 12mm"),
            source.replace("sheet Second", "sheet First"),
            source.replace("ground rail", "joint rail = rigid(a, b)"),
            source.replace("study Test", "study Rail"),
        ] {
            assert!(parse_file(&conflict).unwrap_err().message.contains("duplicate"));
        }
        Ok(())
    }

    #[test]
    fn upgrading_old_sources_preserves_every_other_byte() -> Result<(), Error> {
        let src = "// @id(3) 日本語\r\nsolidscript 1\r\npart Body {\r\n\t@id(10) stock = box() // @id(3)\r\n\
                   @ id ( 11 )\tsketch p on XY { @id(12)a = point() }\r\n\
                   material \"@id(4)\"\r\n}\r\npart Also { @id(10) stock = box() }\r\n\
                   study Stress of Body { @id(10) raw = 100N }";
        let diagnostic = parse_file(src).unwrap_err();
        assert_eq!((diagnostic.line, diagnostic.column), (4, 2));
        assert!(diagnostic.message.contains("upgrade"));
        let upgraded = upgrade_legacy_ids(src)?;
        assert_eq!(upgraded, src.replace("@id(10) stock", "stock").replace("@ id ( 11 )\t", "").replace("@id(12)a", "a"));
        assert_eq!(upgrade_legacy_ids(&upgraded)?, upgraded);
        assert!(parse_file(&upgraded)?.has_stubs());
        let multiline = part("@id(// keep me\r\n1) a = box()");
        assert_eq!(upgrade_legacy_ids(&multiline)?, part("// keep me\r\n a = box()"));
        Ok(())
    }

    #[test]
    fn upgrade_refuses_invalid_ids_placements_and_name_collisions() {
        for bad in [
            "@id(0) a = box()",
            "@id(18446744073709551616) a = box()",
            "@id(-1) a = box()",
            "@id(1) a = box(); @id(01) b = box()",
            "@id(3) sketch p on XY { @id(3) q = line() }",
            "@id(1) a = box(); @id(2) a = box()",
            "@id(1) let dim = 5mm",
            "@id(1) check true",
            "@id(1) @id(2) a = box()",
            "a = @id(1) box()",
            "@other(1) a = box()",
            "@id(1)",
        ] {
            assert!(upgrade_legacy_ids(&part(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn quantities() {
        assert_eq!(split_quantity("+1.2E-5  kg"), Some(("+1.2E-5", "kg")));
        assert_eq!(split_quantity("-3"), Some(("-3", "")));
        for bad in ["", "1.", "e2", "1e-", "2mile", "1+2", "0mm ", " 3", "NaN"] {
            assert_eq!(split_quantity(bad), None, "{bad}");
        }
    }

    #[test]
    fn rejects_invalid_structure() {
        for body in [
            "param a = 1; let a = 2",
            "@id(1) a = f(); @id(01) b = f()",
            "@id(0) a = f()",
            "@id(18446744073709551616) a = f()",
            "a = f(a: 1, a: 2)",
            "param a = 2yd",
            "param a = 1 +",
            "let b = [a, 2)",
            "require label:",
            "x = a = 2",
            "for i in items {}",
            "fn f() {}",
            "x = while()",
            "a = f(,)",
            "} part Other {",
        ] {
            assert!(parse(&part(body)).is_err(), "{body}");
        }
        assert!(parse("solidscript 2\npart Rail {}").is_err());
        assert!(parse("solidscript 1\npart Rail {").is_err());
        let error = parse(&part("x = α")).unwrap_err();
        assert_eq!((error.line, error.column), (3, 5));
    }

    #[test]
    fn measurements_and_assertions_have_separate_kinds() -> Result<(), Error> {
        let text = part("check volume(stock); check area_limit: area(stock) < 30mm2; require capacity: volume(stock) >= 10mm3");
        let doc = parse(&text)?;
        assert_eq!(doc.items[0].kind, Kind::Check);
        assert_eq!(doc.items[1].kind, Kind::Check);
        assert_eq!(doc.items[1].name, "area_limit");
        assert_eq!(doc.items[2].kind, Kind::Require);
        for bad in ["check", "check bad:", "@id(1) check x", "check a: 1; require a: true"] {
            assert!(parse(&part(bad)).is_err());
        }
        Ok(())
    }

    #[test]
    fn input_limits() {
        let nested = |n| part(&format!("x = {}1{}", "f(".repeat(n), ")".repeat(n)));
        assert!(parse(&nested(64)).is_ok());
        assert!(parse(&nested(65)).is_err());
        let mut src = part("");
        src.push_str(&" ".repeat(MAX_BYTES - src.len()));
        assert!(parse(&src).is_ok());
        src.push(' ');
        assert!(parse(&src).is_err());
    }

    #[test]
    fn conveyor_preserves_definitions_roles_and_edits() -> Result<(), Error> {
        let src = include_str!("../../../docs/solidscript/examples/conveyor.solid");
        let file = parse_file(src)?;
        assert!(!file.has_stubs());
        assert!(parse(src).is_err());
        use DefinitionKind::*;
        let names: Vec<_> = file.definitions.iter().map(|d| (d.kind, d.name.as_str())).collect();
        assert_eq!(names, [(Sketch, "Ring"), (Part, "Sleeve"), (Part, "Frame"), (Assembly, "Roller"), (Assembly, "Conveyor"), (Drawing, "Shop")]);
        let frame = &file.definitions[2];
        assert_eq!(frame.items[2].kind, Kind::Sketch);
        assert_eq!(frame.items[2].children[3].kind, Kind::Constraint);
        assert_eq!(frame.items[2].children[5].kind, Kind::Pattern);
        assert_eq!(file.definitions[3].items[1].kind, Kind::Occurrence);
        let rollers = &file.definitions[4].items[5];
        assert_eq!(rollers.kind, Kind::Pattern);
        let text = |id: ExprId| &src[file.expressions[id].span.clone()];
        assert_eq!(text(rollers.values[0]), "Roller(diameter: diameter)");
        assert_eq!(text(rollers.values[1]), "stations");
        let shop = &file.definitions[5];
        assert_eq!(shop.subject.map(text), Some("Conveyor"));
        assert_eq!(shop.items[3].kind, Kind::View { placement: ViewPlacement::Above, at: false, scale: false });
        assert_eq!(shop.items[7].kind, Kind::Dimension { tolerance: true, at: false });
        assert!(matches!(edit::set_literal(src, src, "diameter", "33"), Err(edit::EditError::Ambiguous)));
        let wider = edit::set_literal(src, src, "Frame.base.width", "37").unwrap();
        assert_eq!(wider, src.replacen("36mm", "37mm", 1));
        let changed = edit::set_literal(src, src, "Conveyor.span", "204").unwrap();
        assert_eq!(changed, src.replacen("200mm", "204mm", 1));
        assert_eq!(edit::set_literal(&changed, &changed, "Conveyor.span", "200").unwrap(), src);
        Ok(())
    }

    #[test]
    fn sketches_patterns_and_configurations() -> Result<(), Error> {
        let src = part(
            r#"
            use layout = sketch("layout.solid", size: 6mm)
            sketch plan on XY {
                axis = line([0mm,0mm], [0mm,12mm], construction: true)
                keep length(axis) == 12mm
                ring = circle(radius: 20mm)
            }
            blank = solid.extrude(plan.ring, distance: 8mm)
            pattern bolts = circular(count: 4, radius: 14mm) {
                hole(blank.top, d: 3mm)
                rim = chamfer(blank.top, distance: 0.25mm)
            }
            material "6061-T6"
            appearance blank.top = paint("blue")
            config Light {
                suppress bolts[1]
                override layout.size = 4mm
            }
            output [blank, bolts]"#,
        );
        let doc = parse(&src)?;
        assert_eq!(doc.items[1].children[1].kind, Kind::Keep);
        assert_eq!(&src[doc.items[3].name_span.clone().unwrap()], "bolts");
        assert_eq!(doc.items[3].children.len(), 2);
        assert_eq!(doc.items[6].children[0].kind, Kind::Suppress);
        assert_eq!(doc.items[6].children[1].kind, Kind::Override);
        assert_eq!(doc.items[7].kind, Kind::Output);
        Ok(())
    }

    #[test]
    fn links_motion_layout_and_multiple_sheets() -> Result<(), Error> {
        let src = r#"solidscript 1
assembly Drive {
    param ratio = 3
    sketch layout on XY { shaft = point([0mm,0mm]) }
    use base = part("parts/base.solid", width: 60mm)
    use motor = assembly("motor.solid")
    pinion = Gear(teeth: 12) at layout.shaft
    ground base
    joint input = revolute(base.axis, motor.axis)
    mate output_axis = parallel(base.axis, pinion.axis)
    rigid(pinion.axis, motor.axis)
    relation drive = gear(input, output_axis, ratio: -ratio)
    pose Start { input = 15deg }
    override motor.length = 40mm
    require fits: clearance(base, pinion) >= 1mm
}
drawing Build of Drive {
    sheet Overview = A3 {
        view front at [80mm,90mm] scale 1/2
        view right beside front at [170mm,90mm]
        section A through Drive.base.axis at [80mm,40mm]
        detail B of front at [90mm,80mm] scale 2
        dimension Drive.ratio tolerance 1 at [75mm,20mm]
        note "Ø6 // \"A\" {日本語}" at [15mm,30mm]
    }
    sheet Parts = A4 { bom at [50mm,50mm] }
}"#;
        let file = parse_file(src)?;
        let drive = &file.definitions[0];
        assert_eq!(drive.items[2].kind, Kind::Use);
        assert_eq!(drive.items[4].values.len(), 2);
        assert_eq!(drive.items[6].kind, Kind::Joint);
        assert_eq!(drive.items[10].kind, Kind::Pose);
        let overview = &file.definitions[1].items[0];
        assert_eq!(overview.kind, Kind::Sheet);
        assert_eq!(overview.children[4].kind, Kind::Dimension { tolerance: true, at: true });
        assert_eq!(overview.children[5].kind, Kind::Note);
        Ok(())
    }

    #[test]
    fn rejects_wrong_scopes_and_broken_grammar() {
        for body in [
            "",
            "planet Earth {}",
            "part A {}\nassembly A {}",
            "part A { ground x }",
            "part A { @id(3) sketch p on XY { @id(3) q = line() } }",
            "part P { sketch p { x = y } }",
            "sketch S { joint a = rigid(x,y) }",
            "sketch S { constrain a }",
            "part A { x = kernel.box() }",
            "part A { material 7 = steel }",
            "part P { pattern a = circular(count: 2) {} }",
            "part A { p = pattern M() }",
            "part P { pattern p = rows { for i in list {} } }",
            "part A { config S { param n = 1 } }",
            "assembly A { use b = part(x) }",
            "assembly A { use b = other(\"x\") }",
            "assembly A { use b = part(\"\") }",
            "assembly A { ground f() }",
            "assembly A { joint x = y }",
            "assembly A { ground a + b }",
            "drawing D {}",
            "drawing D of part() {}",
            "drawing D of A { view front }",
            "drawing D of A { view front at X at Y }",
            "drawing D of A { section A above V }",
            "drawing D of A { sheet S = A4 { sheet A3 } }",
            "part A { view front at xy }",
            "part A { @id(2) param n = 2 }",
            "part A { x = \"unterminated }",
            "part A { x = \"bad\\q\" }",
            "assembly A { x = 1; x = 2 }",
            "part A { let ok = true && }",
            "part A { if x {} }",
            "assembly A { while true {} }",
            "part Plate { study Wrong of Plate {} }",
            "assembly Drive { for i in range(5) {} }",
            "study Broken of Plate { [ }",
            "study Broken of Plate { \"}\" ",
            "feature K(a: Length, a: Length) -> Body {}",
            "study Broken {}",
            "query Missing() {}",
        ] {
            assert!(parse_file(&format!("solidscript 1\n{body}")).is_err(), "{body}");
        }
    }

    #[test]
    fn unsupported_profiles_preserve_their_exact_bodies() -> Result<(), Error> {
        let src = include_str!("../../../docs/solidscript/examples/future.solid");
        let file = parse_file(src)?;
        assert!(file.has_stubs());
        assert_eq!(file.definitions.len(), 4);
        for (def, kind) in file.definitions[1..].iter().zip([StubKind::Study, StubKind::Feature, StubKind::Setup]) {
            assert_eq!(def.kind, DefinitionKind::Stub(kind));
            assert!(def.items.is_empty());
            assert!(src[def.span.clone()].ends_with(&format!("{{{}}}", &src[def.body.clone()])));
        }
        let raw = " // } ]\r\n  for i in 0..5 { load([10N, \"\\\"}µ\"]) }\r\n";
        let src = format!(
            "solidscript 1\r\nquery Q(v: Body) -> Bool {{{raw}}}\r\njob Export {{}}\nscene Demo of Fixture {{}}\ninterface Motor {{}}\nfield Foam {{}}\npart Fixture {{}}"
        );
        let file = parse_file(&src)?;
        assert_eq!(file.definitions.len(), 6);
        assert_eq!(file.definitions[5].kind, DefinitionKind::Part);
        assert_eq!(&src[file.definitions[0].body.clone()], raw);
        Ok(())
    }

    #[test]
    fn published_examples_parse_and_report_their_profile() {
        for (source, unsupported) in [
            (include_str!("../../../docs/solidscript/README.md"), false),
            (include_str!("../../../docs/solidscript/language.md"), false),
            (include_str!("../../../docs/solidscript/kernel.md"), true),
        ] {
            let mut count = 0;
            for sample in source.split("```solidscript\n").skip(1) {
                let (snippet, _) = sample.split_once("```").unwrap();
                assert_eq!(parse_file(snippet).unwrap().has_stubs(), unsupported, "{snippet}");
                count += 1;
            }
            assert!(count > 0);
        }
    }
    #[test]
    fn command_inventory_fits_static_paths() {
        // Exercise only the spelling of each ID. Even a syntactically valid call
        // must pass a separate schema and effect check before it could run.
        let inventory = include_str!("../../../docs/features.md");
        let mut seen = HashSet::new();
        for row in inventory.lines().filter(|row| row.starts_with('|')) {
            let Some(field) = row.split('|').nth(2).map(str::trim) else { continue };
            let Some(id) = field.strip_prefix('`').and_then(|s| s.strip_suffix('`')) else { continue };
            if seen.insert(id) {
                let source = part(&format!("let value = {id}()"));
                let doc = parse(&source).unwrap();
                let expr = &doc.expressions[doc.items[0].values[0]];
                let ExprKind::Call { callee, .. } = expr.kind else { panic!("invalid command path {id}") };
                assert_eq!(&source[doc.expressions[callee].span.clone()], id);
            }
        }
        assert!(seen.contains("solid.box"));
        assert!(seen.contains("sketch.constraint.coincident"));
        assert!(seen.contains("assembly.bom"));
    }

    #[test]
    fn parsing_is_bounded_on_hostile_text() {
        let source = include_str!("../../../docs/solidscript/examples/conveyor.solid");
        for (offset, _) in source.char_indices() {
            let _ = parse_file(&source[..offset]);
        }
        let nested = format!("solidscript 1\nscene Future {}{}", "{".repeat(65), "}".repeat(65));
        assert!(parse_file(&nested).is_err());
        let tail = "a || b && c < d + e * f(";
        let deep = part(&format!("x = {}true{}", tail.repeat(64), ")".repeat(64)));
        assert!(parse_file(&deep).is_ok());
    }
}
