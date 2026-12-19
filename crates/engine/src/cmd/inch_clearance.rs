//! Clearance holes for inch screws (#32100): ASME B18.2.8's table, #0 to 1-1/2, beside ISO 273's
//! metric one in `features`. The table is in inches, as the standard gives it; a diameter leaves
//! here in millimetres, the inch value times 25.4 exactly.

/// ASME B18.2.8's clearance holes for inch screws: (size, close, normal, loose fit), the
/// diameters in inches, #0 to 1-1/2. The sizes are named as `clearance` lists them: a numbered
/// size with its `#`, a fraction of an inch with its `"`.
const TABLE: [(&str, f64, f64, f64); 20] = [
    ("#0", 0.067, 0.076, 0.094),
    ("#2", 0.094, 0.102, 0.116),
    ("#4", 0.120, 0.128, 0.144),
    ("#5", 0.141, 0.156, 0.172),
    ("#6", 0.154, 0.170, 0.185),
    ("#8", 0.180, 0.196, 0.213),
    ("#10", 0.206, 0.221, 0.238),
    ("1/4\"", 0.266, 0.281, 0.297),
    ("5/16\"", 0.328, 0.344, 0.359),
    ("3/8\"", 0.391, 0.406, 0.422),
    ("7/16\"", 0.453, 0.469, 0.484),
    ("1/2\"", 0.531, 0.562, 0.609),
    ("5/8\"", 0.656, 0.688, 0.734),
    ("3/4\"", 0.781, 0.812, 0.906),
    ("7/8\"", 0.906, 0.938, 1.031),
    ("1\"", 1.031, 1.094, 1.156),
    ("1-1/8\"", 1.156, 1.219, 1.312),
    ("1-1/4\"", 1.281, 1.344, 1.438),
    ("1-3/8\"", 1.438, 1.500, 1.609),
    ("1-1/2\"", 1.562, 1.625, 1.734),
];

/// The range [`TABLE`] covers, for a message.
pub(super) const RANGE: &str = "#0 to 1-1/2\"";

/// The inch sizes `clearance` lists, smallest first: `#0` to `1-1/2"`.
pub fn sizes() -> Vec<String> {
    TABLE.iter().map(|r| r.0.to_string()).collect()
}

/// Whether `size` is written as an inch screw size, in the table or not: a numbered size (`#10`,
/// `No. 10`), a fraction of an inch (`1/4`, `1-1/2`), a size marked with `"` or `in`, or one with
/// its threads per inch (`1-8`) or its thread series (`1/4-20 UNC`). A plain number (`6`, `M6`)
/// is a metric size.
pub(super) fn looks_inch(size: &str) -> bool {
    parts(size).is_some()
}

/// The table's row for an inch screw size, written any way [`looks_inch`] reads: `1/4`, `1/4"`,
/// `1/4 in`, `1/4-20`, `1/4-20 UNC`, `#10`, `#10-24`, `No. 10`, `1-1/2`, `1 1/2`. None for a
/// size the table does not have.
fn row(size: &str) -> Option<&'static (&'static str, f64, f64, f64)> {
    let name = parts(size)?;
    TABLE.iter().find(|r| r.0.trim_end_matches('"') == name)
}

/// The size as the table names it, without its `"` (`1/4`, `1-1/2`, `#10`), for a size written
/// as an inch screw size; None for anything else.
fn parts(size: &str) -> Option<String> {
    let mut s = size.trim().to_ascii_lowercase();
    let mut marked = false;
    // The thread series after the size: `1/4-20 UNC`.
    for series in [" unef", " unc", " unf", " un"] {
        if let Some(rest) = s.strip_suffix(series) {
            s = rest.trim_end().to_string();
            marked = true;
            break;
        }
    }
    // The threads per inch: `1/4-20`, `#10-24`, `1-8`, but not the whole inch of `1-1/2`.
    if let Some((head, tpi)) = s.rsplit_once('-')
        && !tpi.is_empty()
        && tpi.trim().bytes().all(|b| b.is_ascii_digit())
        && !head.trim().is_empty()
    {
        s = head.trim_end().to_string();
        marked = true;
    }
    // The inch mark: `1/4"`, `1/4 in`.
    for mark in ["\"", "in"] {
        if let Some(rest) = s.strip_suffix(mark) {
            s = rest.trim_end().to_string();
            marked = true;
            break;
        }
    }
    // A numbered size: `#10`, `No. 10`, `no 10`.
    for number in ["#", "no.", "no"] {
        if let Some(rest) = s.strip_prefix(number) {
            let n = rest.trim();
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            // `#010` is `#10`; `#0` keeps its one zero.
            let n = n.trim_start_matches('0');
            return Some(format!("#{}", if n.is_empty() { "0" } else { n }));
        }
    }
    // A whole inch and a fraction, written with a space: `1 1/2` is `1-1/2`.
    let s = match s.split_once(' ') {
        Some((whole, fraction)) if fraction.contains('/') => format!("{whole}-{}", fraction.trim()),
        _ => s,
    };
    let fractional = s.contains('/');
    let readable = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'/' || b == b'-');
    (readable && (marked || fractional)).then_some(s)
}

/// The size as the table lists it ([`sizes`]: `1/4"`, `#10`), for any way `clearance` takes it.
/// None outside the table.
pub(super) fn size_name(size: &str) -> Option<String> {
    row(size).map(|r| r.0.to_string())
}

/// ASME B18.2.8's clearance hole diameter for an inch screw size and a fit (`close`, `normal` or
/// `loose`; `fine`, `medium` and `coarse` are older names), in inches. None for a size or fit
/// outside the table.
pub fn diameter_in(size: &str, fit: &str) -> Option<f64> {
    let row = row(size)?;
    match fit {
        "close" | "fine" => Some(row.1),
        "normal" | "medium" => Some(row.2),
        "loose" | "coarse" => Some(row.3),
        _ => None,
    }
}

/// [`diameter_in`] in millimetres: the inch value times 25.4, kept to the nanometre so that
/// floating-point noise does not reach the hole (0.281 in is 7.1374 mm).
pub(super) fn diameter_mm(size: &str, fit: &str) -> Option<f64> {
    diameter_in(size, fit).map(|d| (d * 25.4 * 1e6).round() / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_of_writing_an_inch_size_finds_its_row() {
        for written in ["1/4", "1/4\"", "1/4 in", "1/4in", "1/4-20", "1/4-20 UNC", "1/4-28 UNF", " 1/4 - 20 ", "1/4-32 UNEF"] {
            assert_eq!(size_name(written).as_deref(), Some("1/4\""), "{written}");
        }
        for written in ["#10", "#10-24", "#10-32 UNF", "No. 10", "no.10", "No 10", "#010"] {
            assert_eq!(size_name(written).as_deref(), Some("#10"), "{written}");
        }
        for written in ["1-1/2", "1-1/2\"", "1 1/2", "1-1/2-6 UNC", "1 1/2-12"] {
            assert_eq!(size_name(written).as_deref(), Some("1-1/2\""), "{written}");
        }
        for written in ["1\"", "1 in", "1-8", "1-8 UNC"] {
            assert_eq!(size_name(written).as_deref(), Some("1\""), "{written}");
        }
        assert_eq!(size_name("#0").as_deref(), Some("#0"));
    }

    #[test]
    fn a_metric_size_or_one_the_table_lacks_is_not_found() {
        for metric in ["1", "6", "M6", "m6", "M6x1", "10", "1.5", ""] {
            assert!(!looks_inch(metric), "{metric} is metric");
            assert_eq!(size_name(metric), None, "{metric}");
        }
        for missing in ["1/16", "#1", "#3", "#12", "2\"", "1-3/4", "3/32-48", "No. 7"] {
            assert!(looks_inch(missing), "{missing} reads as inch");
            assert_eq!(size_name(missing), None, "{missing} is not in ASME B18.2.8's table");
        }
        for nonsense in ["#", "No.", "#1/4", "1/4 mm", "-20", "1/4-", "\""] {
            assert_eq!(size_name(nonsense), None, "{nonsense}");
        }
    }

    #[test]
    fn the_table_runs_upward_and_each_fit_is_wider_than_the_last() {
        let mut last = 0.0;
        for (size, close, normal, loose) in TABLE {
            assert!(close < normal && normal < loose, "{size}");
            assert!(close > last, "{size} after the size before it");
            last = close;
            assert_eq!(size_name(size).as_deref(), Some(size), "a listed name finds its own row");
        }
        assert_eq!(sizes().len(), 20);
    }

    #[test]
    fn a_diameter_is_the_inch_value_times_25_4() {
        assert_eq!(diameter_in("1/4-20", "normal"), Some(0.281));
        assert_eq!(diameter_mm("1/4-20", "normal"), Some(7.1374));
        assert_eq!(diameter_mm("#10", "close"), Some(5.2324));
        assert_eq!(diameter_mm("1-1/2", "loose"), Some(44.0436));
        assert_eq!(diameter_mm("#0", "medium"), Some(1.9304), "an older name for normal");
        assert_eq!(diameter_mm("1/4", "snug"), None, "no such fit");
    }
}
