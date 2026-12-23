//! Pull only source-owned literal parameters. Never open the incoming document in a session.
use solidcraft_doc::expr::unit_info;
use solidcraft_engine::Session;
use solidcraft_io::{is_design_container, read_design, write_design_container};
use solidscript_lab::{Kind, edit::set_literal, parse, split_quantity};

fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// Interpret only a single signed literal. No expression from the incoming file
// reaches the native evaluator. A bare number uses the parameter's declared unit.
fn number_in(expression: &str, declared: &str, target: &str) -> Result<String, String> {
    // Document expressions spell powers with superscripts. Only normalize
    // the two suffixes understood by the SolidScript reader.
    let normalized = expression.trim().replace("mm²", "mm2").replace("mm³", "mm3");
    let (number, suffix) = split_quantity(&normalized).ok_or("expected a native numeric literal")?;
    let target = crate::values::native_unit(target);
    let suffix = crate::values::native_unit(suffix);
    let (kind, scale) = unit_info(if suffix.is_empty() { declared } else { suffix }).ok_or("unknown native unit")?;
    let (wanted, divisor) = unit_info(target).ok_or("unknown source unit")?;
    if kind != wanted || unit_info(declared).map(|u| u.0) != Some(wanted) {
        return Err("incompatible parameter units".into());
    }
    let n = number.parse::<f64>().map_err(message)?;
    let native = n * scale;
    let converted = if scale == divisor { n } else { native / divisor };
    if !native.is_finite() || !converted.is_finite() || converted * divisor != native || (n != 0.0 && native == 0.0) {
        return Err("number cannot round-trip in the source unit".into());
    }
    Ok(converted.to_string())
}

/// The caller supplies a fresh replay of this exact source and checks the
/// returned source through the normal build before committing it.
pub fn pull(source: &str, original: &Session, edited_bytes: &[u8]) -> Result<String, String> {
    let part = parse(source).map_err(message)?;
    if !is_design_container(edited_bytes) {
        return Err("expected a native .sc container".into());
    }
    let edited = read_design(edited_bytes).map_err(message)?;
    if edited.newer_file.is_some() || !edited.load_warnings.is_empty() || edited.faces_renumbered {
        return Err("cannot pull from a newer or repaired document".into());
    }
    // Pass the original through the same persistence boundary (format stamps,
    // serialization defaults). Session caches and container previews are not
    // document inputs. Compare all saved document fields after substituting
    // just the literal expressions, including parameter order and comments.
    let mut expected = read_design(&write_design_container(&original.doc).map_err(message)?).map_err(message)?;
    if expected.params.len() != edited.params.len() {
        return Err("native parameter list changed".into());
    }
    let mut patched = source.to_owned();
    let mut changes = 0;
    for (old, new) in expected.params.iter_mut().zip(&edited.params) {
        if old.expr == new.expr {
            continue;
        }
        changes += 1;
        // Each checked patch reparses the file. Bound work on untrusted input.
        if changes > 64 {
            return Err("pull supports at most 64 changed parameters at once".into());
        }
        if old.model || old.name != new.name || old.unit != new.unit {
            return Err("cannot pull model parameters, renames or unit changes".into());
        }
        let item = part
            .items
            .iter()
            .find(|i| i.kind == Kind::Param && i.name == old.name)
            .ok_or_else(|| format!("{} is not a source parameter", old.name))?;
        let (before, unit) =
            source.get(item.rhs.clone()).and_then(split_quantity).ok_or_else(|| format!("{} is not a literal parameter", old.name))?;
        let previous = number_in(&old.expr, &old.unit, unit)?;
        if previous != before.parse::<f64>().map_err(message)?.to_string() {
            return Err(format!("{} differs from the source snapshot", old.name));
        }
        let value = number_in(&new.expr, &old.unit, unit)?;
        if value != previous {
            let path = format!("{}.{}", part.name, old.name);
            patched = set_literal(&patched, &patched, &path, &value).map_err(message)?;
        }
        old.expr.clone_from(&new.expr);
    }
    if expected.to_json_checked().map_err(message)? != edited.to_json_checked().map_err(message)? {
        return Err("native document changes extend beyond literal parameter values".into());
    }
    Ok(patched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SOURCE: &str = "solidscript 1\r\npart Rail {\r\n  param span = 12  cm // ±\r\n  let half = span / 2\r\n}\r\n";

    fn fixture() -> Session {
        let mut session = Session::default();
        crate::values::add_parameter(&mut session, "span", "12 cm").unwrap();
        crate::values::add_parameter(&mut session, "half", "span / 2").unwrap();
        session
    }

    #[test]
    fn native_area_and_volume_units() {
        assert_eq!(number_in("250 mm²", "mm²", "mm2").unwrap(), "250");
        assert_eq!(number_in("3.5 mm³", "mm³", "mm3").unwrap(), "3.5");
        assert!(number_in("250 mm²", "mm²", "mm3").is_err());
    }

    #[test]
    fn native_change_keeps_source_units_and_trivia() {
        let original = fixture();
        let mut edited = Session::new(original.doc.as_ref().clone());
        edited.execute("parameters.change", &json!({"name":"span","expression":"155 mm"})).unwrap();
        let bytes = write_design_container(&edited.doc).unwrap();
        assert_eq!(pull(SOURCE, &original, &bytes).unwrap(), SOURCE.replace("12  cm", "15.5  cm"));
        std::sync::Arc::make_mut(&mut edited.doc).name.push_str(" renamed");
        assert!(pull(SOURCE, &original, &write_design_container(&edited.doc).unwrap()).is_err());
    }

    #[test]
    fn refuses_let_formula_and_metadata_changes() {
        let original = fixture();
        for args in [
            json!({"name":"half","expression":"3 mm"}),
            json!({"name":"span","expression":"1 mm + 2 mm"}),
            json!({"name":"span","expression":"20 mm","comment":"new"}),
        ] {
            let mut edited = Session::new(original.doc.as_ref().clone());
            edited.execute("parameters.change", &args).unwrap();
            assert!(pull(SOURCE, &original, &write_design_container(&edited.doc).unwrap()).is_err());
        }
    }
}
