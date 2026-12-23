//! Lower a restricted numeric tree into the document's expression language.
use serde_json::json;
use solidcraft_doc::{DocError, expr};
use solidcraft_engine::Session;
use solidscript_lab::{ExprId, ExprKind, SourceFile, split_quantity};
use std::collections::HashSet;

const MAX_LEN: usize = 4096;
const MAX_DEPTH: usize = 48;

pub fn native_unit(s: &str) -> &str {
    match s {
        "mm2" => "mm²",
        "mm3" => "mm³",
        _ => s,
    }
}

fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !expr::is_reserved(s)
}

pub fn formula(source: &str, file: &SourceFile, id: ExprId, known: &HashSet<String>) -> Result<String, String> {
    let mut text = String::new();
    emit(source, file, id, known, &mut text, 0)?;
    Ok(text)
}

// Both grammars agree on precedence for these four operators. Retain explicit
// groups and discard trivia, especially line comments inside multiline groups.
fn emit(source: &str, file: &SourceFile, id: ExprId, known: &HashSet<String>, out: &mut String, depth: usize) -> Result<(), String> {
    if depth >= MAX_DEPTH {
        return Err("native arithmetic exceeds 48 tree levels".into());
    }
    let node = file.expressions.get(id).ok_or("invalid arithmetic expression ID")?;
    let text = source.get(node.span.clone()).ok_or("invalid arithmetic source span")?;
    let child = |i, buf: &mut String| emit(source, file, i, known, buf, depth + 1);
    match &node.kind {
        ExprKind::Number => {
            if text.len() > MAX_LEN {
                return Err("numeric literal too long".into());
            }
            let (number, unit) = split_quantity(text).ok_or("invalid quantity")?;
            let unit = native_unit(unit);
            if !number.parse::<f64>().is_ok_and(f64::is_finite) || expr::unit_info(unit).is_none() {
                return Err(format!("invalid native quantity '{text}'"));
            }
            out.push_str(number);
            if !unit.is_empty() {
                out.push(' ');
                out.push_str(unit);
            }
        }
        ExprKind::Name => {
            if text.len() > MAX_LEN || !identifier(text) || !known.contains(text) {
                return Err(format!("expected a prior parameter or let binding, found '{text}'"));
            }
            out.push_str(text);
        }
        ExprKind::Group(value) => {
            out.push('(');
            child(*value, out)?;
            out.push(')');
        }
        ExprKind::Unary { op, operand } if matches!(op.as_str(), "+" | "-") => {
            out.push_str(op);
            child(*operand, out)?;
        }
        ExprKind::Binary { left, op, right } if matches!(op.as_str(), "+" | "-" | "*" | "/") => {
            child(*left, out)?;
            out.push(' ');
            out.push_str(op);
            out.push(' ');
            child(*right, out)?;
        }
        _ => return Err("native arithmetic supports quantities, prior parameters, groups and + - * / only".into()),
    }
    if out.len() > MAX_LEN {
        return Err("native expression exceeds 4096 bytes".into());
    }
    Ok(())
}

/// Bind only the output of formula. Both param and let become editable native
/// user parameters. The add command rejects collisions, including model names.
pub fn add_parameter(session: &mut Session, name: &str, formula: &str) -> Result<(), String> {
    if !identifier(name) {
        return Err(format!("invalid or reserved native parameter name '{name}'"));
    }
    // Native auto-inference gives a bare scalar a length unit. Explicitly
    // preserve the evaluated kind, including unitless counts and ratios.
    let (values, _) = session.doc.param_values();
    let value = expr::eval_with(formula, &|key| values.get(key).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter '{key}'"))))
        .map_err(|e| format!("{name}: {e}"))?;
    let kind = value.kind().ok_or_else(|| format!("{name}: unsupported native dimension"))?;
    let args = json!({"name": name, "expression": formula, "unit": kind.default_unit()});
    session.execute("parameters.add", &args).map(|_| ()).map_err(|e| format!("{name}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lower(value: &str) -> Result<String, String> {
        let src = format!("solidscript 1\npart Rail {{\nlet result = {value}\n}}");
        let file = solidscript_lab::parse_file(&src).unwrap();
        let id = file.definitions[0].items[0].values[0];
        formula(&src, &file, id, &HashSet::from(["gauge".to_string()]))
    }

    #[test]
    fn restricted_arithmetic() {
        assert_eq!(lower("8mm").unwrap(), "8 mm");
        assert_eq!(lower("gauge * 2").unwrap(), "gauge * 2");
        assert_eq!(lower("-(gauge // note\n + 1cm) / 2").unwrap(), "-(gauge + 1 cm) / 2");
        for bad in ["missing", "sqrt(4)", "gauge.top", "1 % 2", "1e999", "true"] {
            assert!(lower(bad).is_err(), "{bad}");
        }
        assert!(lower(&format!("{}1", "1+".repeat(1000))).is_err());
    }

    #[test]
    fn native_bindings_keep_dimensions_and_references() {
        let mut session = Session::default();
        for (name, source) in [("gauge", "8mm"), ("doubled", "gauge * 2"), ("qty", "5")] {
            add_parameter(&mut session, name, &lower(source).unwrap()).unwrap();
        }
        assert!(add_parameter(&mut session, "gauge", "30 mm").is_err());
        let (values, _) = session.doc.param_values();
        assert_eq!(values["doubled"], expr::Value::length(16.0));
        assert_eq!(values["qty"], expr::Value::num(5.0));
        assert!(add_parameter(&mut session, "invalid_sum", "gauge + 2 deg").is_err());
    }
}
