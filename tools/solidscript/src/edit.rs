use crate::{Item, Kind, parse_file, split_quantity};
use std::fmt;

#[derive(Debug)]
pub enum EditError {
    Stale,
    Syntax(crate::Error),
    MissingParam,
    Ambiguous,
    Unsupported,
    Computed,
    InvalidNumber,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stale => f.write_str("source changed since the parameter was read"),
            Self::Syntax(error) => write!(f, "{error}"),
            Self::MissingParam => f.write_str("no parameter with that name"),
            Self::Ambiguous => f.write_str("ambiguous parameter, supply the full path"),
            Self::Unsupported => f.write_str("cannot edit a file with unsupported definitions"),
            Self::Computed => f.write_str("parameter must contain a single numeric literal"),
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
    if base != current {
        return Err(EditError::Stale);
    }
    let doc = parse_file(current).map_err(EditError::Syntax)?;
    if doc.has_stubs() {
        return Err(EditError::Unsupported);
    }
    let mut found = None;
    let scope = name.split_once('.');
    for def in &doc.definitions {
        match scope {
            Some((owner, rest)) if def.name == owner => {
                find_param(&def.items, rest, true, &mut found)?;
            }
            Some(_) => {}
            None => find_param(&def.items, name, false, &mut found)?,
        }
    }
    let param = found.ok_or(EditError::MissingParam)?;
    let rhs = current.get(param.rhs.clone()).ok_or(EditError::Computed)?;
    let (number, _) = split_quantity(rhs).ok_or(EditError::Computed)?;
    if split_quantity(value) != Some((value, "")) || !value.parse::<f64>().is_ok_and(f64::is_finite) {
        return Err(EditError::InvalidNumber);
    }

    // Both byte boundaries come from the parser. Leave even the unit separator intact.
    let start = param.rhs.start;
    let mut proposed = current.to_owned();
    proposed.replace_range(start..start + number.len(), value);
    parse_file(&proposed).map_err(EditError::Syntax)?;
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
}
