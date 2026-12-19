//! Emit new declarations or patch the value spans of existing ones. Feature IDs,
//! parameter names and document property names are separate namespaces.
use super::{Bytes, History, Key, Tag, at, guard, parse, plain, property_key, text_field};
use serde_json::Value;
use std::collections::BTreeMap;

const PREFIX: &str = "/** @jsxImportSource solidcraft */\nexport default (\n  ";
const SUFFIX: &str = "\n  </history>\n);\n";

struct Row<'a> {
    key: Key,
    fields: Vec<(&'a str, &'a Value)>,
}

impl Key {
    fn name(&self) -> &'static str {
        match self {
            Key::Root => "history",
            Key::Parameter(_) => "parameter",
            Key::Feature(_) => "feature",
            Key::Property(_) => "property",
        }
    }
}

fn rows(doc: &Value) -> Result<Vec<Row<'_>>, String> {
    let obj = doc.as_object().ok_or("Expected a document")?;
    let mut list = vec![Row {
        key: Key::Root,
        fields: vec![("format", obj.get("format").ok_or("Missing format")?), ("units", obj.get("units").ok_or("Missing units")?)],
    }];
    for kind in ["params", "features"] {
        for item in obj.get(kind).and_then(Value::as_array).ok_or_else(|| format!("Expected a {kind} array"))? {
            let entry = item.as_object().ok_or_else(|| format!("Expected an object in {kind}"))?;
            let key = if kind == "features" {
                Key::Feature(entry.get("id").and_then(Value::as_u64).ok_or("Expected a feature id")?)
            } else {
                Key::Parameter(text_field(entry, "name").ok_or("Expected a parameter name")?.into())
            };
            let mut fields: Vec<_> = entry.iter().map(|(k, v)| (k.as_str(), v)).collect();
            fields.sort_by_key(|(k, _)| match *k {
                "id" => 0,
                "type" => 1,
                "name" => 2,
                "expr" => 3,
                "unit" => 4,
                "radius" | "diameter" | "angle" | "length" | "width" | "height" | "distance" | "operation" | "body" | "sketch" => 5,
                "edge_refs" | "edge_names" | "edges" | "face_names" | "body_names" | "param_names" | "requested_body_names" => 7,
                _ => 6,
            });
            for &(field, _) in &fields {
                if !field.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic()) || !field.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
                {
                    return Err(format!("Cannot represent field {field} as an attribute"));
                }
            }
            list.push(Row { key, fields });
        }
    }
    for (k, v) in obj {
        if matches!(k.as_str(), "format" | "units" | "params" | "features") {
            continue;
        }
        if !property_key(k) {
            return Err(format!("Reserved document property {k}"));
        }
        list.push(Row { key: Key::Property(k.clone()), fields: vec![("value", v)] });
    }
    Ok(list)
}

// Keep coordinate tuples and short records together. The longer nested
// structures (sketch curves, edge references, assembly links) wrap by item.
fn literal(v: &Value, indent: usize) -> Result<String, String> {
    if indent > 64 {
        return Err("History literal nesting is too deep".into());
    }
    let mut items = Vec::new();
    let (left, right) = match v {
        Value::Object(obj) => {
            for (key, value) in obj {
                items.push(format!("{}: {}", serde_json::to_string(key).map_err(|e| e.to_string())?, literal(value, indent + 2)?));
            }
            ('{', '}')
        }
        Value::Array(array) => {
            for value in array {
                items.push(literal(value, indent + 2)?)
            }
            ('[', ']')
        }
        _ => return serde_json::to_string(v).map_err(|e| e.to_string()),
    };
    let length: usize = items.iter().map(|s| s.len() + 2).sum();
    if length + indent <= 114 && !items.iter().any(|s| s.contains('\n')) {
        return Ok(format!("{left}{}{right}", items.join(", ")));
    }
    if length > guard::SIZE {
        return Err("History source exceeds 64 MiB".into());
    }
    let pad = " ".repeat(indent);
    let content = items.join(&format!(",\n{pad}  "));
    Ok(format!("{left}\n{pad}  {content}\n{pad}{right}"))
}

fn attribute(v: &Value) -> Result<String, String> {
    if let Some(s) = v.as_str().filter(|s| plain(s)) {
        return Ok(format!("\"{s}\""));
    }
    Ok(format!("{{{}}}", literal(v, 6)?))
}

impl Row<'_> {
    fn render(&self) -> Result<String, String> {
        let mut line = format!("<{}", self.key.name());
        if let Key::Property(name) = &self.key {
            line.push_str(&format!(" name={}", attribute(&Value::from(name.as_str()))?));
        }
        let mut column = line.len();
        for &(key, value) in &self.fields {
            let attr = format!("{key}={}", attribute(value)?);
            if column + attr.len() > 112 {
                line.push_str("\n      ");
                column = 6;
            } else {
                line.push(' ');
                column += 1;
            }
            line.push_str(&attr);
            column += attr.len();
        }
        line.push_str(if self.key == Key::Root { ">" } else { " />" });
        Ok(line)
    }
}

fn verified(source: String, doc: &Value) -> Result<String, String> {
    if &parse(&source)?.document != doc {
        return Err("History text does not match the design".into());
    }
    Ok(source)
}

/// Emit one independently editable feature per native timeline entry.
pub fn emit(doc: &Value) -> Result<String, String> {
    let mut source = String::from(PREFIX);
    for row in rows(doc)? {
        if row.key != Key::Root {
            source.push_str("\n    ")
        }
        source.push_str(&row.render()?);
        if source.len() > guard::SIZE {
            return Err("History source exceeds 64 MiB".into());
        }
    }
    source.push_str(SUFFIX);
    verified(source, doc)
}

impl History {
    fn check_comments(&self, source: &str, span: &Bytes) -> Result<(), String> {
        let i = self.comments.partition_point(|c| c.end <= span.start);
        if let Some(comment) = self.comments.get(i).filter(|c| c.start < span.end) {
            return Err(at(source, comment.start, "Move the comment outside the changed value or removed tag before editing"));
        }
        Ok(())
    }

    fn patch(&self, source: &str, tag: &Tag, before: &Row<'_>, after: &Row<'_>) -> Result<String, String> {
        let mut edits = Vec::new();
        let mut fields = BTreeMap::from_iter(before.fields.iter().copied());
        let mut added = String::new();
        for &(name, value) in &after.fields {
            match fields.remove(name) {
                Some(old) if old == value => {}
                Some(_) => edits.push((tag.attrs.get(name).ok_or("Missing field span")?.1.clone(), attribute(value)?)),
                None => added.push_str(&format!(" {name}={}", attribute(value)?)),
            }
        }
        for name in fields.keys() {
            edits.push((tag.attrs.get(*name).ok_or("Missing field span")?.0.clone(), String::new()));
        }
        if !added.is_empty() {
            let at = tag.span.end.saturating_sub(2);
            edits.push((at..at, added));
        }
        edits.sort_by_key(|(range, _)| range.start);
        let mut out = String::new();
        let mut cursor = tag.span.start;
        for (range, replacement) in edits {
            self.check_comments(source, &range)?;
            out.push_str(source.get(cursor..range.start).ok_or("Conflicting field edits")?);
            out.push_str(&replacement);
            cursor = range.end;
        }
        out.push_str(source.get(cursor..tag.span.end).ok_or("Invalid tag span")?);
        Ok(out)
    }
}

/// Edit only changed fields. Match records by identity even when a timeline edit
/// reorders them. Retain all inter-tag text, including comments, byte for byte.
pub fn rewrite(source: &str, doc: &Value) -> Result<String, String> {
    let old = parse(source)?;
    if old.document == *doc {
        return Ok(source.to_owned());
    }
    let previous: BTreeMap<_, _> = rows(&old.document)?.into_iter().map(|row| (row.key.clone(), row)).collect();
    let mut order = Vec::new();
    let mut updated = BTreeMap::new();
    for row in rows(doc)? {
        let text = match (old.records.get(&row.key), previous.get(&row.key)) {
            (Some(tag), Some(before)) => old.patch(source, tag, before, &row)?,
            _ => row.render()?,
        };
        if updated.insert(row.key.clone(), text).is_some() {
            return Err("Ambiguous history identifier".into());
        }
        order.push(row.key);
    }
    let mut slots: Vec<_> = old.records.iter().collect();
    slots.sort_by_key(|(_, tag)| tag.span.start);
    let mut output = String::new();
    let mut cursor = 0;
    let mut features = order.iter().filter(|key| matches!(key, Key::Feature(_)));
    let mut params = order.iter().filter(|key| matches!(key, Key::Parameter(_)));
    let take = |next: &mut dyn Iterator<Item = &Key>, output: &mut String| -> Result<(), String> {
        for key in next {
            output.push_str(updated.get(key).ok_or("Missing record")?);
            if old.records.contains_key(key) {
                return Ok(());
            }
            output.push_str("\n    ");
        }
        Err("History order is ambiguous".into())
    };
    for (key, tag) in slots {
        output.push_str(source.get(cursor..tag.span.start).ok_or("Conflicting history edits")?);
        cursor = tag.span.end;
        if !updated.contains_key(key) {
            old.check_comments(source, &tag.span)?;
            continue;
        }
        match key {
            Key::Feature(_) => take(&mut features, &mut output)?,
            Key::Parameter(_) => take(&mut params, &mut output)?,
            _ => output.push_str(updated.get(key).ok_or("Missing record")?),
        }
    }
    for key in params.chain(features).chain(order.iter().filter(|key| matches!(key, Key::Property(_)) && !old.records.contains_key(key))) {
        output.push_str("\n    ");
        output.push_str(updated.get(key).ok_or("Missing record")?);
    }
    output.push_str(source.get(cursor..).ok_or("Invalid closing tag")?);
    verified(output, doc)
}
