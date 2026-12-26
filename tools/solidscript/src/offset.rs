//! Edit one generated station without rewriting the generator or its inputs.
use crate::{Dialect, ExprKind, Kind, generator::find, parse_file, syntax::instance, units::split_literal};

/// The offset replaces any previous delta. None explicitly removes the
/// override. The caller owns the original snapshot and publication.
pub fn set_offset(base: &str, current: &str, target: &str, value: Option<&str>) -> Result<String, String> {
    if base != current {
        return Err("source changed since the snapshot was taken".into());
    }
    let file = parse_file(current).map_err(|e| e.to_string())?;
    if file.dialect != Dialect::SolidScript1 {
        return Err("instance overrides are a SolidScript extension. The Partdown source is unchanged".into());
    }
    let (path, slot) = target.strip_suffix(']').and_then(|s| s.rsplit_once('[')).ok_or("expected Definition.binding[index]")?;
    let slot = slot.parse::<usize>().map_err(|_| "expected a zero-based integer")?;
    let (feature, items) = find(current, &file, path)?;
    let existing = items.iter().filter(|item| item.kind == Kind::InstanceOverride).find_map(|item| {
        let (n, i, id) = instance(current, &file, item)?;
        (feature.name == n && i == slot).then_some((item, id))
    });
    let mut edited = current.to_owned();
    if let Some(value) = value {
        if value.len() > 1024 || value.contains(['\r', '\n']) {
            return Err("expected a literal offset vector".into());
        }
        let vector = value.trim().strip_prefix('[').and_then(|v| v.strip_suffix(']')).ok_or("expected [x, y] or [x, y, z]")?;
        let coords = vector.split(',').map(str::trim).collect::<Vec<_>>();
        if !matches!(coords.len(), 2 | 3) || coords.iter().any(|s| split_literal(s, false).is_none()) {
            return Err("expected two or three literal lengths".into());
        }
        if let Some((_, id)) = existing {
            let Some(ExprKind::List(nodes)) = file.expressions.get(id).map(|expr| &expr.kind) else {
                return Err("expected literal coordinates".into());
            };
            if coords.len() != nodes.len() {
                return Err("offset dimensionality changed".into());
            }
            for (&expr, coord) in nodes.iter().zip(coords).rev() {
                let span = file.expressions.get(expr).ok_or("invalid coordinate")?.span.clone();
                if split_literal(current.get(span.clone()).ok_or("invalid range")?, false).is_none() {
                    return Err("edit the driver of a computed offset".into());
                }
                edited.replace_range(span, coord);
            }
        } else {
            let statement = format!("override {}[{slot}] {{ offset = [{}] }}", feature.name, coords.join(", "));
            let tail = current.get(feature.span.end..).ok_or("invalid feature span")?;
            let rest = tail.trim_start_matches([' ', '\t', '\r']);
            if (rest.starts_with("//") || rest.starts_with('\n'))
                && let Some(end) = tail.find('\n')
            {
                let nl = if tail.get(..end).is_some_and(|s| s.ends_with('\r')) { "\r\n" } else { "\n" };
                let prefix = current.get(..feature.span.start).ok_or("invalid start")?;
                let indent = prefix.rsplit('\n').next().filter(|s| s.trim().is_empty()).unwrap_or("  ");
                edited.insert_str(feature.span.end + end + 1, &format!("{indent}{statement}{nl}"));
            } else {
                edited.insert_str(feature.span.end, &format!("; {statement}"));
            }
        }
    } else {
        let (item, _) = existing.ok_or("no offset at that station")?;
        let mut span = item.span.clone();
        if current.get(span.clone()).is_none_or(|s| s.contains("//")) {
            return Err("preserve the comment before removing this override".into());
        }
        let prefix = current.get(..span.start).ok_or("invalid override start")?;
        let suffix = current.get(span.end..).ok_or("invalid override end")?;
        let indent = prefix.rsplit('\n').next().unwrap_or_default();
        if prefix.ends_with("; ") {
            span.start -= 2;
        } else if indent.trim().is_empty() && (suffix.starts_with("\r\n") || suffix.starts_with('\n')) {
            span.start -= indent.len();
            span.end += if suffix.starts_with('\r') { 2 } else { 1 };
        } else if suffix.starts_with(';') {
            span.end += 1;
        }
        edited.replace_range(span, "");
    }
    // The read pass re-evaluates every override, including cardinality, unit,
    // and dimension checks. A refusal returns no partial source.
    parse_file(&edited).map_err(|e| e.to_string())?;
    Ok(edited)
}
