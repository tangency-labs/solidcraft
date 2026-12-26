pub use crate::offset::set_offset;
use crate::{Definition, DefinitionKind, ExprKind, Item, Kind, SourceFile, parse_file, split_quantity};
use std::fmt;

#[derive(Debug)]
pub enum EditError {
    Stale,
    Syntax(crate::Error),
    MissingParam,
    MissingPart,
    InvalidFeature,
    MissingArgument,
    Ambiguous,
    Unsupported,
    Computed,
    InvalidNumber,
    InvalidSuppression,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stale => f.write_str("source changed since the snapshot was taken"),
            Self::Syntax(error) => write!(f, "{error}"),
            Self::MissingPart => f.write_str("no part with that name"),
            Self::InvalidFeature => f.write_str("expected one named feature call"),
            Self::MissingArgument => f.write_str("unknown argument label or index"),
            Self::MissingParam => f.write_str("no parameter with that name"),
            Self::Ambiguous => f.write_str("ambiguous parameter, supply the full path"),
            Self::Unsupported => f.write_str("cannot edit a file with unsupported definitions"),
            Self::Computed => f.write_str("value must contain a single numeric literal"),
            Self::InvalidSuppression => f.write_str("expected a single Partdown statement on the selected line"),
            Self::InvalidNumber => f.write_str("enter a finite number without units"),
        }
    }
}

impl std::error::Error for EditError {}

fn find_param<'a>(items: &'a [Item], path: &str, qualified: bool, found: &mut Option<&'a Item>) -> Result<(), EditError> {
    let scope = path.split_once('.');
    for item in items {
        if item.kind == Kind::Param && item.name == path {
            if found.is_some() {
                return Err(EditError::Ambiguous);
            }
            *found = Some(item);
        }
        if item.children.is_empty() {
            continue;
        }
        match scope {
            Some((owner, rest)) if item.name == owner => {
                find_param(&item.children, rest, true, found)?;
            }
            None if !qualified => find_param(&item.children, path, false, found)?,
            _ => {}
        }
    }
    Ok(())
}

/// Edit a parameter from an unchanged source snapshot. The caller owns persistence.
pub fn set_literal(base: &str, current: &str, name: &str, value: &str) -> Result<String, EditError> {
    let doc = snapshot(base, current)?;
    let mut found = None;
    for def in &doc.definitions {
        if !name.contains('.') {
            find_param(&def.items, name, false, &mut found)?;
        } else if let Some(rest) = name.strip_prefix(&def.name).and_then(|s| s.strip_prefix('.')) {
            find_param(&def.items, rest, true, &mut found)?;
        }
    }
    let param = found.ok_or(EditError::MissingParam)?;
    replace_number(current, param.rhs.clone(), value, doc.dialect)
}

fn snapshot(base: &str, current: &str) -> Result<SourceFile, EditError> {
    if base != current {
        return Err(EditError::Stale);
    }
    let doc = parse_file(current).map_err(EditError::Syntax)?;
    if doc.has_stubs() {
        return Err(EditError::Unsupported);
    }
    Ok(doc)
}

fn target<'a>(doc: &'a SourceFile, owner: &str) -> Result<&'a Definition, EditError> {
    doc.definitions.iter().find(|d| d.kind == DefinitionKind::Part && d.name == owner).ok_or(EditError::MissingPart)
}

fn replace_number(current: &str, span: std::ops::Range<usize>, value: &str, dialect: crate::Dialect) -> Result<String, EditError> {
    let start = span.start;
    let rhs = current.get(span).ok_or(EditError::Computed)?;
    if value.len() > crate::MAX_BYTES {
        return Err(EditError::InvalidNumber);
    }
    let (number, unit) = crate::units::split_literal(rhs, dialect == crate::Dialect::Partdown3).ok_or(EditError::Computed)?;
    let valid = if value.contains('/') {
        dialect == crate::Dialect::Partdown3 && !unit.is_empty() && split_quantity(&format!("{value} {unit}")) == Some((value, unit))
    } else {
        split_quantity(value) == Some((value, ""))
    };
    if !valid || crate::quantity_value(value).is_none() {
        return Err(EditError::InvalidNumber);
    }

    // Both byte boundaries come from the parser. Leave even the unit separator intact.

    let mut proposed = current.to_owned();
    proposed.replace_range(start..start + number.len(), value);
    parse_file(&proposed).map_err(EditError::Syntax)?;
    Ok(proposed)
}

fn arguments<'a>(doc: &'a SourceFile, item: &Item) -> Result<&'a [crate::Argument], EditError> {
    if (item.kind == Kind::Feature
        || doc.dialect == crate::Dialect::Partdown3
            && matches!(
                item.kind,
                Kind::Entity
                    | Kind::Use
                    | Kind::Occurrence
                    | Kind::Frame
                    | Kind::Joint
                    | Kind::Mate
                    | Kind::Physics
                    | Kind::Fit
                    | Kind::Close
                    | Kind::Arm
                    | Kind::Tolerance
                    | Kind::Datum
            ))
        && !item.name.is_empty()
        && let [root] = item.values.as_slice()
        && let Some(ExprKind::Call { args, .. }) = doc.expressions.get(*root).map(|expr| &expr.kind)
    {
        return Ok(args);
    }
    Err(EditError::InvalidFeature)
}

/// Update one direct call argument by label or zero-based source position.
pub fn set_argument(base: &str, current: &str, owner: &str, feature: &str, argument: &str, value: &str) -> Result<String, EditError> {
    let doc = snapshot(base, current)?;
    let part = doc
        .definitions
        .iter()
        .find(|d| {
            d.name == owner && (d.kind == DefinitionKind::Part || doc.dialect == crate::Dialect::Partdown3 && d.kind == DefinitionKind::Assembly)
        })
        .ok_or(EditError::MissingPart)?;
    let mut path = feature.split('.');
    let mut items = &part.items;
    let item = loop {
        let name = path.next().filter(|s| !s.is_empty()).ok_or(EditError::InvalidFeature)?;
        let item = items.iter().find(|item| item.name == name).ok_or(EditError::InvalidFeature)?;
        if item.kind != Kind::Sketch || doc.dialect != crate::Dialect::Partdown3 {
            if path.next().is_some() {
                return Err(EditError::InvalidFeature);
            }
            break item;
        }
        items = &item.children;
    };
    let args = arguments(&doc, item)?;
    let arg = if argument.bytes().all(|b| b.is_ascii_digit()) {
        argument.parse::<usize>().ok().and_then(|index| args.get(index))
    } else {
        args.iter().find(|a| a.label.as_deref() == Some(argument))
    }
    .ok_or(EditError::MissingArgument)?;
    let expr = doc.expressions.get(arg.value).ok_or(EditError::Computed)?;
    replace_number(current, expr.span.clone(), value, doc.dialect)
}

/// Enable or suppress exactly one complete statement on a 1-based line.
/// Preserve whitespace, CRLFs, the original command and any trailing comment.
/// A continuation or shared line is ambiguous and cannot be toggled this way.
pub fn set_suppressed(base: &str, current: &str, line: usize, suppressed: bool) -> Result<String, EditError> {
    let doc = snapshot(base, current)?;
    if doc.dialect != crate::Dialect::Partdown3 {
        return Err(EditError::InvalidSuppression);
    }
    let mut lines = current.split_inclusive('\n');
    let start = lines.by_ref().take(line.checked_sub(1).ok_or(EditError::InvalidSuppression)?).map(str::len).sum::<usize>();
    let raw = lines.next().ok_or(EditError::InvalidSuppression)?;
    let payload = raw.trim_start_matches([' ', '\t']);
    let pos = start + raw.len() - payload.len();
    let marker = "//off ";
    let marked = payload.starts_with(marker);
    let mut result = current.to_owned();
    if marked {
        result.replace_range(pos..pos + marker.len(), "");
    }
    let restored = if marked { parse_file(&result).map_err(EditError::Syntax)? } else { doc };
    let end = start + raw.len() - if marked { marker.len() } else { 0 };
    let mut items = restored.definitions.iter().flat_map(|d| d.items.iter()).collect::<Vec<_>>();
    while let Some(item) = items.pop() {
        if item.span.start == pos && item.span.end <= end {
            let tail = result[item.span.end..end].trim_start();
            if !tail.is_empty() && !tail.starts_with("//") {
                return Err(EditError::InvalidSuppression);
            }
            if suppressed {
                result.insert_str(pos, marker);
                parse_file(&result).map_err(EditError::Syntax)?;
            }
            return Ok(result);
        }
        items.extend(&item.children);
    }
    Err(EditError::InvalidSuppression)
}

fn line_indent(prefix: &str) -> Option<&str> {
    prefix.rsplit('\n').next().filter(|s| s.trim_matches([' ', '\t']).is_empty())
}

/// Append one call without reformatting the part or moving its closing trivia.
pub fn append_feature(base: &str, current: &str, owner: &str, statement: &str) -> Result<String, EditError> {
    let doc = snapshot(base, current)?;
    let part = target(&doc, owner)?;
    let statement = statement.trim_matches([' ', '\t']);
    if statement.len() > crate::MAX_BYTES || statement.contains(['\r', '\n']) {
        return Err(EditError::InvalidFeature);
    }
    let prefix = current.get(..part.body.end).ok_or(EditError::MissingPart)?;
    let newline = if prefix.contains("\r\n") { "\r\n" } else { "\n" };
    let closing = line_indent(prefix);
    let at = prefix.len() - closing.map_or(0, str::len);
    let leading = if closing.is_some() { "" } else { newline };
    let outer = current.get(..part.span.start).and_then(line_indent).unwrap_or_default();
    let fallback = format!("{outer}  ");
    let indent = part.items.iter().rev().find_map(|item| current.get(..item.span.start).and_then(line_indent)).unwrap_or(&fallback);
    let tail = if closing.is_none() { outer } else { "" };
    let mut proposed = current.to_owned();
    proposed.insert_str(at, &format!("{leading}{indent}{statement}{newline}{tail}"));

    // Require the parser to consume exactly the supplied bytes as one new item.
    // This also rejects trailing comments, extra separators and scope escapes.
    let reopened = parse_file(&proposed).map_err(EditError::Syntax)?;
    let updated = target(&reopened, owner)?;
    let added = updated.items.last().ok_or(EditError::InvalidFeature)?;
    let start = at + leading.len() + indent.len();
    if added.kind != Kind::Feature || updated.items.len() != part.items.len() + 1 || added.span != (start..start + statement.len()) {
        return Err(EditError::InvalidFeature);
    }
    arguments(&reopened, added)?;
    Ok(proposed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(rhs: &str) -> String {
        format!("solidscript 1\npart Rail {{\n  param span = {rhs}\n  let half = span / 2\n}}\n")
    }

    #[test]
    fn preserves_comments_units_spacing_and_crlf() {
        let source = "solidscript 1\r\npart Rail {\r\n  // ±120\r\n  param span = 120  mm  // 120\r\n}\r\n";
        let edited = set_literal(source, source, "span", "9.25").unwrap();
        assert_eq!(edited, source.replace("= 120", "= 9.25"));
    }

    #[test]
    fn replaces_sign_and_exponent() {
        let source = part("-1.2e+2mm");
        let edited = set_literal(&source, &source, "span", "-2e-3").unwrap();
        assert_eq!(edited, part("-2e-3mm"));
    }

    #[test]
    fn keeps_unitless_values_unitless() {
        let source = part("5");
        assert_eq!(set_literal(&source, &source, "span", "12").unwrap(), part("12"));
    }

    #[test]
    fn refuses_even_whitespace_drift() {
        let source = part("5");
        assert!(matches!(set_literal(&source, &format!("{source}\n"), "span", "6"), Err(EditError::Stale)));
    }

    #[test]
    fn leaves_computed_parameters_alone() {
        let source = part("120mm / 2");
        assert!(matches!(set_literal(&source, &source, "span", "6"), Err(EditError::Computed)));
    }

    #[test]
    fn requires_a_named_parameter() {
        let source = part("120mm");
        for name in ["half", "unknown"] {
            assert!(matches!(set_literal(&source, &source, name, "6"), Err(EditError::MissingParam)));
        }
    }

    #[test]
    fn rejects_overflow_units_and_injected_syntax() {
        let source = part("120mm");
        for value in ["", "NaN", "inf", "1e999", "6cm", "6 ", "1+1", "1\nparam x = 2", "1//"] {
            assert!(matches!(set_literal(&source, &source, "span", value), Err(EditError::InvalidNumber)), "{value:?}");
        }
    }

    #[test]
    fn only_full_paths_disambiguate_nested_names() {
        let src = "solidscript 1\npart Plate {\nsketch profile on XY {\nparam width = 3mm\n}\n}\npart Rail {\nparam width = 4mm\n}\n";
        assert!(matches!(set_literal(src, src, "width", "5"), Err(EditError::Ambiguous)));
        for bad_path in ["Plate.width", "profile.width", "Rail.profile.width"] {
            assert!(matches!(set_literal(src, src, bad_path, "5"), Err(EditError::MissingParam)));
        }
        assert_eq!(set_literal(src, src, "Plate.profile.width", "5").unwrap(), src.replace("3mm", "5mm"));
        assert_eq!(set_literal(src, src, "Rail.width", "5").unwrap(), src.replace("4mm", "5mm"));
        let unique = src.replace("width = 4mm", "height = 4mm");
        assert_eq!(set_literal(&unique, &unique, "width", "5").unwrap(), unique.replace("3mm", "5mm"));
    }

    #[test]
    fn stub_blocks_even_an_unrelated_edit() {
        let src = part("2mm") + "study Strength of Rail {\nload = 120N\n}\n";
        assert!(matches!(set_literal(&src, &src, "Rail.span", "5"), Err(EditError::Unsupported)));
    }

    const SRC: &str = "solidscript 1\r\npart Plate {\r\n\tparam span = 7mm\r\n\tstock = box(span, 8mm, 2 * span) // ±\r\n}\r\npart Other {}\r\n";
    const ADD: &str = "raised = solid.offset_face(faces: [stock.top], distance: -2  mm)";

    #[test]
    fn append_and_adjust_are_byte_reversible() {
        let next = append_feature(SRC, SRC, "Plate", ADD).unwrap();
        assert_eq!(next, SRC.replacen("}", &format!("\t{ADD}\r\n}}"), 1));
        let edit = set_argument(&next, &next, "Plate", "raised", "distance", "4.5").unwrap();
        assert_eq!(edit, next.replace("-2  mm", "4.5  mm"));
        assert_eq!(set_argument(&edit, &edit, "Plate", "raised", "1", "-2").unwrap(), next);
        assert_eq!(set_argument(SRC, SRC, "Plate", "stock", "1", "6").unwrap(), SRC.replace("8mm", "6mm"));
    }

    #[test]
    fn append_rejects_collisions_injection_and_wrong_scope() {
        for bad in [
            "stock = box()",
            "@id(10) other = box()",
            "x = box(); y = box()",
            "x = box() //",
            "x = box()\n}",
            "let x = box()",
            "x = 42",
            "x = box() } part X { y = box()",
        ] {
            assert!(append_feature(SRC, SRC, "Plate", bad).is_err(), "{bad}");
        }
        assert!(append_feature(SRC, SRC, "Absent", ADD).is_err());
        assert!(append_feature(SRC, "", "Plate", ADD).is_err());
        let stub = format!("{SRC}study Strength of Plate {{}}");
        assert!(matches!(append_feature(&stub, &stub, "Plate", ADD), Err(EditError::Unsupported)));
    }

    #[test]
    fn arguments_reject_references_formulas_and_bad_selectors() {
        for arg in ["0", "2", "3", "-1", "+1", "span", ""] {
            assert!(set_argument(SRC, SRC, "Plate", "stock", arg, "7").is_err(), "{arg}");
        }
        assert!(set_argument(SRC, SRC, "Plate", "stock", "1", "2,3").is_err());
        assert!(set_argument(SRC, SRC, "Plate", "span", "0", "2").is_err());
        assert!(set_argument(SRC, "", "Plate", "stock", "1", "2").is_err());
    }

    #[test]
    fn single_statement_suppression_keeps_trivia_and_refuses_shared_lines() {
        let src = "partdown 3\r\npart \"Fin\" {\r\n    // why: fit\r\n    sketch front on xy {\r\n        a = circle(d:12 mm) // ø\r\n    }\r\n    b = extrude(\r\n        front, 3 mm)\r\n    let x = 1; let y = 2\r\n}\r\n";
        let off = set_suppressed(src, src, 5, true).unwrap();
        assert_eq!(off, src.replace("a = circle", "//off a = circle"));
        assert_eq!(set_suppressed(&off, &off, 5, false).unwrap(), src);
        assert!(set_suppressed(src, &off, 5, false).is_err());
        for line in [0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11, usize::MAX] {
            assert!(set_suppressed(src, src, line, true).is_err(), "{line}");
        }
        let old = "solidscript 1\npart partdown { param x = 2mm/s }";
        assert!(matches!(set_literal(old, old, "x", "5"), Err(EditError::Computed)));
    }
}
