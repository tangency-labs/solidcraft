//! Static TSX interchange for native editable history. One feature per tag. No JS,
//! user imports or command replay. Callers must validate the resulting document,
//! including references to external assets, as they would any other design input.
use std::collections::BTreeMap;
use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use serde_json::{Map, Value};

mod edit;
mod guard;
#[cfg(test)]
mod tests;
pub use edit::{emit, rewrite};

/// Shared UTF-8 input budget for standalone readers and native documents.
pub const MAX_BYTES: usize = guard::SIZE;

type Object = Map<String, Value>;
type Bytes = Range<usize>;

/// All spans are half-open UTF-8 byte ranges in the original source.
pub struct History {
    pub document: Value,
    pub features: BTreeMap<u64, Bytes>,
    pub parameters: BTreeMap<String, Bytes>,
    records: BTreeMap<Key, Tag>,
    comments: Vec<Bytes>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Debug)]
enum Key {
    Root,
    Parameter(String),
    Feature(u64),
    Property(String),
}

struct Tag {
    span: Bytes,
    attrs: BTreeMap<String, (Bytes, Bytes)>,
}

fn at(source: &str, pos: usize, problem: impl std::fmt::Display) -> String {
    let (line, col) = super::strip::line_col(source, source.floor_char_boundary(pos));
    format!("{line}:{col}: {problem}")
}

fn bytes(span: Span) -> Bytes {
    span.start as usize..span.end as usize
}

fn safe(key: &str) -> bool {
    !matches!(key, "__proto__" | "constructor" | "prototype")
}

fn property_key(key: &str) -> bool {
    safe(key) && !matches!(key, "" | "format" | "units" | "name" | "params" | "features")
}

fn literal(source: &str, expr: &Expression<'_>) -> Result<Value, String> {
    let err = |msg| at(source, expr.span().start as usize, msg);
    match expr {
        Expression::ObjectExpression(o) => {
            let mut object = Object::new();
            for field in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = field else { return Err(err("Object spread is not supported")) };
                let key = match &p.key {
                    PropertyKey::StaticIdentifier(i) => i.name.as_str(),
                    PropertyKey::StaticStringLiteral(s) => s.value.as_str().ok_or_else(|| err("Invalid string key"))?,
                    _ => return Err(err("Use a literal object key")),
                };
                if p.shorthand || !safe(key) || object.contains_key(key) {
                    return Err(at(source, p.span.start as usize, "Unsafe or duplicate key, method or shorthand"));
                }
                object.insert(key.to_owned(), literal(source, &p.value)?);
            }
            Ok(Value::Object(object))
        }
        Expression::ArrayExpression(a) => a
            .elements
            .iter()
            .map(|item| literal(source, item.as_expression().ok_or_else(|| err("Use an array without holes or spreads"))?))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Expression::BooleanLiteral(b) => Ok(Value::Bool(b.value)),
        Expression::NullLiteral(_) => Ok(Value::Null),
        Expression::StringLiteral(s) => Ok(Value::from(s.value.as_str().ok_or_else(|| err("Invalid string"))?)),
        Expression::NumericLiteral(_) | Expression::UnaryExpression(_) => {
            // Preserve integer IDs and float round trips, including negative zero.
            let number = source.get(bytes(expr.span())).and_then(|s| serde_json::from_str::<serde_json::Number>(s).ok());
            number.map(Value::Number).ok_or_else(|| err("Use a finite decimal number"))
        }
        _ => Err(err("Use a literal value, without functions, imports or expressions")),
    }
}

fn fields(source: &str, node: &JSXElement<'_>) -> Result<(Object, Tag), String> {
    let mut attrs = BTreeMap::new();
    let mut object = Object::new();
    let open = &node.opening_element;
    if open.type_arguments.is_some() {
        return Err(at(source, open.span.start as usize, "Unexpected type arguments"));
    }
    for item in &open.attributes {
        let err = |msg| at(source, item.span().start as usize, msg);
        let JSXAttributeItem::Attribute(attr) = item else { return Err(err("Attribute spread is not supported")) };
        let JSXAttributeName::Identifier(id) = &attr.name else { return Err(err("Expected a field name")) };
        let key = id.name.as_str();
        if !safe(key) || matches!(key, "key" | "__self" | "__source" | "children") || object.contains_key(key) {
            return Err(err("Reserved or duplicate field"));
        }
        let value = attr.value.as_ref().ok_or_else(|| err("Expected an explicit value"))?;
        let data = match value {
            JSXAttributeValue::StringLiteral(s) => {
                let text = s.value.as_str().ok_or_else(|| err("Invalid string"))?;
                if !plain(text) || source.get(bytes(s.span)).is_none_or(|v| v.contains('&')) {
                    return Err(err("Use a quoted string in braces for special characters"));
                }
                Value::from(text)
            }
            JSXAttributeValue::ExpressionContainer(c) => literal(source, c.expression.as_expression().ok_or_else(|| err("Empty field"))?)?,
            _ => return Err(err("Expected a literal value")),
        };
        object.insert(key.to_owned(), data);
        attrs.insert(key.to_owned(), (bytes(attr.span), bytes(value.span())));
    }
    Ok((object, Tag { span: bytes(node.span), attrs }))
}

fn plain(s: &str) -> bool {
    !s.contains(['&', '<', '>', '"', '\\', '\u{2028}', '\u{2029}']) && !s.contains(char::is_control)
}

fn text_field<'a>(object: &'a Object, field: &str) -> Option<&'a str> {
    object.get(field)?.as_str().filter(|s| !s.trim().is_empty())
}

/// Parse a history source without invoking a script runtime.
pub fn parse(source: &str) -> Result<History, String> {
    guard::check(source)?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::tsx()).parse();
    if let Some(error) = parsed.diagnostics.errors().next() {
        return Err(at(source, error.labels.first().map_or(0, |l| l.offset() as usize), &error.message));
    }
    let program = parsed.program;
    let root = match program.body.as_slice() {
        [Statement::ExportDefaultDeclaration(export)] if program.directives.is_empty() && program.hashbang.is_none() => {
            export.declaration.as_expression().map(Expression::without_parentheses)
        }
        _ => None,
    };
    let Some(Expression::JSXElement(root)) = root else { return Err(at(source, 0, "Expected export default (<history …>…</history>)")) };
    let open = &root.opening_element;
    let root_err = |msg| at(source, open.span.start as usize, msg);
    let Some(close) = root.closing_element.as_ref() else { return Err(root_err("Expected </history>")) };
    if !matches!(&open.name, JSXElementName::Identifier(id) if id.name=="history")
        || !matches!(&close.name, JSXElementName::Identifier(id) if id.name=="history")
    {
        return Err(root_err("Expected a history element"));
    }
    let (mut document, mut top) = fields(source, root)?;
    let version = text_field(&document, "format").and_then(|s| s.strip_prefix("solidcraft/"));
    if document.len() != 2
        || !version.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        || text_field(&document, "units").is_none()
    {
        return Err(root_err("Expected format and units on history"));
    }
    top.span = bytes(open.span);
    let mut records = BTreeMap::from([(Key::Root, top)]);
    let mut features = BTreeMap::new();
    let mut parameters = BTreeMap::new();
    let mut list = Vec::new();
    let mut params = Vec::new();
    for child in &root.children {
        let err = |msg| at(source, child.span().start as usize, msg);
        let node = match child {
            JSXChild::Text(t) if t.value.trim().is_empty() => continue,
            JSXChild::ExpressionContainer(c) if matches!(c.expression, JSXExpression::EmptyExpression(_)) => continue,
            JSXChild::Element(node) if node.closing_element.is_none() => node,
            _ => return Err(err("Expected a self-closing parameter, feature or property")),
        };
        let JSXElementName::Identifier(id) = &node.opening_element.name else { return Err(err("Use an intrinsic tag")) };
        let (mut obj, tag) = fields(source, node)?;
        let key = match id.name.as_str() {
            "parameter" => {
                let name = text_field(&obj, "name").ok_or_else(|| err("Expected a parameter name"))?.to_owned();
                if !obj.get("expr").is_some_and(Value::is_string) || !obj.get("unit").is_some_and(Value::is_string) {
                    return Err(err("Expected parameter expr and unit strings"));
                }
                parameters.insert(name.clone(), tag.span.clone());
                params.push(Value::Object(obj));
                Key::Parameter(name)
            }
            "feature" => {
                let id = obj.get("id").and_then(Value::as_u64).filter(|id| *id > 0).ok_or_else(|| err("Expected a positive integer feature id"))?;
                text_field(&obj, "type").ok_or_else(|| err("Expected a feature type"))?;
                features.insert(id, tag.span.clone());
                list.push(Value::Object(obj));
                Key::Feature(id)
            }
            "property" => {
                let name = text_field(&obj, "name").filter(|n| property_key(n)).ok_or_else(|| err("Reserved or missing property name"))?.to_owned();
                if obj.len() != 2 {
                    return Err(err("Expected a property name and value"));
                }
                document.insert(name.clone(), obj.remove("value").ok_or_else(|| err("Expected a property value"))?);
                Key::Property(name)
            }
            _ => return Err(err("Unknown history element")),
        };
        if records.insert(key, tag).is_some() {
            return Err(err("Duplicate feature id, parameter name or property name"));
        }
    }
    document.insert("features".into(), Value::Array(list));
    document.insert("params".into(), Value::Array(params));
    Ok(History {
        document: Value::Object(document),
        features,
        parameters,
        records,
        comments: program.comments.iter().map(|c| bytes(c.span)).collect(),
    })
}
