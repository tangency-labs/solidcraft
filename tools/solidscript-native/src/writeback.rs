//! Pull literal edits and one unambiguous native rename. Only the trusted
//! source replay may enter a session. The incoming document is data.
use crate::{Input, Registry, Snapshot, identity::SEED_SUFFIX};
use serde_json::json;
use solidcraft_doc::{Document, FeatureKind, expr::unit_info};
use solidcraft_engine::Session;
use solidcraft_io::{is_design_container, read_design, write_design_container};
use solidscript_lab::{Kind, edit::set_literal, parse, rename::rename, split_quantity};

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

#[derive(Debug)]
pub struct Pulled {
    pub source: String,
    pub path_change: Option<(String, String)>,
    /// Old and new local feature bindings for the native identity registry.
    /// Public parameter renames only affect the source.
    pub rename: Option<(String, String)>,
}

struct Rename<'a> {
    old: &'a str,
    new: &'a str,
    feature: Option<u64>,
}

// Restrict the proposal before running any command. Feature IDs and their
// order must match. Public parameters have no ID, so one changed name in
// the same slot is the only accepted rename. Compare all metadata below.
fn proposed_rename<'a>(original: &'a Document, edited: &'a Document) -> Result<Option<Rename<'a>>, String> {
    if original.features.len() != edited.features.len() || original.params.len() != edited.params.len() {
        return Err("native feature or parameter list changed".into());
    }
    let mut change = None;
    for (old, new) in original.features.iter().zip(&edited.features) {
        if old.id != new.id || std::mem::discriminant(&old.kind) != std::mem::discriminant(&new.kind) {
            return Err("native feature identity, type or order changed".into());
        }
        if old.name != new.name {
            // Rebuilding a renamed pattern changes its private seed too.
            // A seed cannot independently propose an authored rename.
            // The whole document, including that seed, must match below.
            if matches!(old.kind, FeatureKind::Hole { .. }) && old.name.ends_with(SEED_SUFFIX) {
                continue;
            }
            if matches!(old.kind, FeatureKind::Import { .. }) {
                return Err("a frozen base has no editable native feature name".into());
            }
            if change.is_some() {
                return Err("pull one rename at a time".into());
            }
            change = Some(Rename { old: &old.name, new: &new.name, feature: Some(old.id) });
        }
    }
    for (old, new) in original.params.iter().zip(&edited.params) {
        if old.name != new.name {
            if old.model || new.model {
                return Err("cannot rename model parameters".into());
            }
            if change.is_some() {
                return Err("pull one rename at a time".into());
            }
            change = Some(Rename { old: &old.name, new: &new.name, feature: None });
        }
    }
    Ok(change)
}

fn persisted(doc: &Document) -> Result<Document, String> {
    read_design(&write_design_container(doc).map_err(message)?).map_err(message)
}

/// The caller supplies a fresh replay of this exact source and checks the
/// returned source through the normal build before committing it.
pub fn pull(snapshot: Snapshot<'_>, original: &Session, edited_bytes: &[u8]) -> Result<Pulled, String> {
    let source = snapshot.text;
    if !is_design_container(edited_bytes) {
        return Err("expected a native .sc container".into());
    }
    let edited = read_design(edited_bytes).map_err(message)?;
    if edited.newer_file.is_some() || !edited.load_warnings.is_empty() || edited.faces_renumbered {
        return Err("cannot pull from a newer or repaired document".into());
    }

    // Reproduce only the selected rename on an independent, trusted replay.
    // This also accounts for dependent expressions changed by the command.
    let mut expected = persisted(&original.doc)?;
    let mut feature_rename = None;
    let mut path_change = None;
    let renamed;
    let source = if let Some(change) = proposed_rename(&original.doc, &edited)? {
        let part = parse(source).map_err(message)?;
        let kind = if change.feature.is_some() { Kind::Feature } else { Kind::Param };
        if !part.items.iter().any(|item| item.kind == kind && item.name == change.old) {
            return Err(format!("{} is not an editable source declaration", change.old));
        }
        let path = format!("{}.{}", part.name, change.old);
        renamed = rename(source, source, &path, change.new)?;
        path_change = Some((path, change.new.to_owned()));
        let mut replay = Session::new(expected);
        replay.refresh();
        if let Some(id) = change.feature {
            replay.execute("timeline.rename", &json!({"feature":id, "name":change.new})).map_err(message)?;
            feature_rename = Some((change.old.to_owned(), change.new.to_owned()));
        } else {
            replay.execute("parameters.rename", &json!({"name":change.old, "new_name":change.new})).map_err(message)?;
        }
        expected = persisted(&replay.doc)?;
        renamed.as_str()
    } else {
        source
    };

    // Use spans in the renamed snapshot, since even an earlier declaration
    // changing length can move every literal in the file.
    let part = parse(source).map_err(message)?;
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
        if old.model || new.model || old.name != new.name || old.unit != new.unit {
            return Err("cannot pull changes to model parameters, parameter order or units".into());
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
    let incoming = edited.to_json_checked().map_err(message)?;
    if expected.to_json_checked().map_err(message)? != incoming {
        // A timeline rename keeps a separate body label and private seed.
        // A source rename rebuilds them from the binding. Accept the latter
        // only when a fresh replay matches the entire incoming document.
        let mismatch = "native document changes extend beyond the allowed rename and literal edits";
        let (Some((old, new)), Some(map)) = (&feature_rename, snapshot.identities) else {
            return Err(mismatch.into());
        };
        let input = Input::new(&patched)?;
        let mut ids = Registry::plan(&input, Some(map), Some((old.as_str(), new.as_str())))?;
        let canonical = input.run(snapshot.base, &mut ids)?;
        if persisted(&canonical.doc)?.to_json_checked().map_err(message)? != incoming {
            return Err(mismatch.into());
        }
    }
    Ok(Pulled { source: patched, rename: feature_rename, path_change })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let pulled = pull(Snapshot::fresh(SOURCE, None), &original, &bytes).unwrap();
        assert_eq!(pulled.source, SOURCE.replace("12  cm", "15.5  cm"));
        assert_eq!(pulled.rename, None);
        std::sync::Arc::make_mut(&mut edited.doc).name.push_str(" renamed");
        assert!(pull(Snapshot::fresh(SOURCE, None), &original, &write_design_container(&edited.doc).unwrap()).is_err());
    }

    const RAIL: &str = "solidscript 1\npart Rail {\n  param span = 12  cm // stock span\n  let half = span / 2\n  stock = box(span, half, 8mm)\n  check volume(stock)\n}\n";

    fn rail() -> Session {
        let rev = crate::apply(RAIL, None, crate::Action::Build).unwrap();
        let mut session = Session::new(read_design(rev.model.as_deref().unwrap()).unwrap());
        session.refresh();
        session
    }

    #[test]
    fn timeline_rename_uses_native_id_and_preserves_comments_and_literals() {
        let original = rail();
        let id = original.doc.features[0].id;
        let mut edited = Session::new(original.doc.as_ref().clone());
        edited.refresh();
        edited.execute("timeline.rename", &json!({"feature":id, "name":"blank"})).unwrap();
        edited.execute("parameters.change", &json!({"name":"span","expression":"155 mm"})).unwrap();
        let result = pull(Snapshot::fresh(RAIL, None), &original, &write_design_container(&edited.doc).unwrap()).unwrap();
        assert_eq!(result.rename, Some(("stock".into(), "blank".into())));
        assert_eq!(result.source, RAIL.replace("stock =", "blank =").replace("volume(stock)", "volume(blank)").replace("12  cm", "15.5  cm"));
        assert_eq!(original.doc.features[0].name, "stock");

        // A separate body or document rename is not implied by renaming the feature.
        let mut wrong = edited.doc.as_ref().clone();
        wrong.features[0].id += 1;
        assert!(proposed_rename(&original.doc, &wrong).is_err());
        edited.doc_mut().features[0].body_names = vec!["Other".into()];
        assert!(pull(Snapshot::fresh(RAIL, None), &original, &write_design_container(&edited.doc).unwrap()).is_err());
    }

    #[test]
    fn public_parameter_rename_updates_formulas_without_rekeying_features() {
        let original = rail();
        let mut edited = Session::new(original.doc.as_ref().clone());
        edited.refresh();
        edited.execute("parameters.rename", &json!({"name":"span","new_name":"length_mm"})).unwrap();
        edited.execute("parameters.change", &json!({"name":"length_mm","expression":"130 mm"})).unwrap();
        let result = pull(Snapshot::fresh(RAIL, None), &original, &write_design_container(&edited.doc).unwrap()).unwrap();
        assert_eq!(result.rename, None);
        assert_eq!(
            result.source,
            RAIL.replace("param span = 12", "param length_mm = 13").replace("half = span", "half = length_mm").replace("box(span", "box(length_mm")
        );

        edited.execute("timeline.rename", &json!({"feature":"stock", "name":"blank"})).unwrap();
        assert!(pull(Snapshot::fresh(RAIL, None), &original, &write_design_container(&edited.doc).unwrap()).is_err());
    }

    #[test]
    fn refuses_let_renames_and_changes_to_the_rewritten_formula() {
        let original = fixture();
        let mut edited = Session::new(original.doc.as_ref().clone());
        edited.execute("parameters.rename", &json!({"name":"half","new_name":"quarter"})).unwrap();
        assert!(pull(Snapshot::fresh(SOURCE, None), &original, &write_design_container(&edited.doc).unwrap()).is_err());

        let mut edited = Session::new(original.doc.as_ref().clone());
        edited.execute("parameters.rename", &json!({"name":"span","new_name":"length_mm"})).unwrap();
        edited.execute("parameters.change", &json!({"name":"half","expression":"length_mm / 4"})).unwrap();
        assert!(pull(Snapshot::fresh(SOURCE, None), &original, &write_design_container(&edited.doc).unwrap()).is_err());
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
            assert!(pull(Snapshot::fresh(SOURCE, None), &original, &write_design_container(&edited.doc).unwrap()).is_err());
        }
    }
}
