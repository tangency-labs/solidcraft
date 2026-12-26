//! `compare` says what changed in the shape between two saved designs: which bodies were added,
//! removed or changed ([`solidcraft_engine::version_compare`]). It reads both files' bytes and
//! never opens either one for editing, so a design in an older format, or one open in a window,
//! compares as it is. Both designs are evaluated here, and the whole comparison stops at
//! `--time-limit`.

use std::time::Duration;

use serde_json::json;
use solidcraft_engine::io::limits::{self, Kind};
use solidcraft_engine::version_compare::{self, Change};

/// How long a comparison may take by default: long enough to evaluate two big designs.
const TIME_LIMIT: f64 = 300.0;
/// The longest `--time-limit` taken: a day.
const MAX_TIME_LIMIT: f64 = 86_400.0;

/// The command's usage, from the same lines the top-level usage lists.
fn usage() -> String {
    crate::command_usage("compare", &[])
}

/// A positive, finite number of `what` from `--name`, at most `max`.
fn number(args: &[String], name: &str, what: &str, max: f64) -> Result<Option<f64>, String> {
    let Some(text) = crate::flag(args, name) else { return Ok(None) };
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() && v > 0.0 && v <= max => Ok(Some(v)),
        _ => Err(format!("compare: {name} wants {what} above 0 and at most {max}, not `{text}`")),
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    const VALUED: &[&str] = &["--tolerance", "--time-limit"];
    crate::known_args("compare", args, VALUED, &["--json"], true)?;
    let mut files = Vec::new();
    let mut i = 0;
    while let Some(a) = args.get(i) {
        if VALUED.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        if a != "--json" {
            files.push(a.as_str());
        }
        i += 1;
    }
    let [a, b] = files[..] else { return Err(usage()) };
    let tolerance = number(args, "--tolerance", "millimetres", 1000.0)?;
    let limit = number(args, "--time-limit", "seconds", MAX_TIME_LIMIT)?.unwrap_or(TIME_LIMIT);
    let read = |path: &str| limits::read(path, Kind::Design).map_err(|e| format!("{path}: {e}"));
    let (bytes_a, bytes_b) = (read(a)?, read(b)?);
    let r = version_compare::compare_design_files((&bytes_a, a), (&bytes_b, b), tolerance, Duration::from_secs_f64(limit))
        .map_err(|e| format!("compare {a} {b}: {e}"))?;
    for warning in &r.warnings {
        solidcraft_engine::note!("warning: {warning}");
    }
    if r.limited {
        solidcraft_engine::note!("warning: the designs are past what one comparison holds, so it is coarser or leaves bodies out");
    }
    if args.iter().any(|x| x == "--json") {
        // The bodies, not the coloured pieces of surface: those are meshes, for a viewer.
        let out = json!({"bodies": r.bodies, "tolerance_mm": r.tolerance, "limited": r.limited, "warnings": r.warnings});
        return crate::print_line(&crate::pretty(&out));
    }
    let volume = |v: Option<f64>| v.map(|v| format!("{v:.1} mm³")).unwrap_or_default();
    let mut unchanged = 0usize;
    for row in &r.bodies {
        let line = match row.change {
            Change::Unchanged => {
                unchanged += 1;
                continue;
            }
            Change::Added => format!("added    {} ({})", row.body, volume(row.volume_b)),
            Change::Removed => format!("removed  {} ({})", row.body, volume(row.volume_a)),
            Change::Changed => format!("changed  {} ({} → {})", row.body, volume(row.volume_a), volume(row.volume_b)),
        };
        crate::print_line(&line)?;
    }
    let changed = r.bodies.len() - unchanged;
    // The engine warns of bodies left out, or read from a linked file that isn't as it was at the save.
    let incomplete = r.limited || !r.warnings.is_empty();
    let (none, note) =
        if incomplete { ("no change in what was compared", "; the comparison may be incomplete, see the warnings") } else { ("no change", "") };
    let summary = match (changed, unchanged) {
        (0, n) => format!("{none}: {n} {} the same", if n == 1 { "body is" } else { "bodies are" }),
        (_, n) => format!("{n} {} unchanged", if n == 1 { "body" } else { "bodies" }),
    };
    crate::print_line(&format!("{summary} (tolerance {:.4} mm){note}", r.tolerance))
}
