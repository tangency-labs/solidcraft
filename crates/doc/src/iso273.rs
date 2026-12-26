//! ISO 273's clearance holes for metric bolts: what `solid.hole`'s `clearance` and a timber joint
//! plate's screw holes (#21885) read.

/// ISO 273's clearance holes for metric bolts: (size, close, normal, loose fit), M1.6 to M64.
fn clearance_table() -> &'static [(f64, f64, f64, f64)] {
    const TABLE: [(f64, f64, f64, f64); 30] = [
        (1.6, 1.7, 1.8, 2.0),
        (2.0, 2.2, 2.4, 2.6),
        (2.5, 2.7, 2.9, 3.1),
        (3.0, 3.2, 3.4, 3.6),
        (3.5, 3.7, 3.9, 4.2),
        (4.0, 4.3, 4.5, 4.8),
        (4.5, 4.8, 5.0, 5.3),
        (5.0, 5.3, 5.5, 5.8),
        (6.0, 6.4, 6.6, 7.0),
        (8.0, 8.4, 9.0, 10.0),
        (10.0, 10.5, 11.0, 12.0),
        (12.0, 13.0, 13.5, 14.5),
        (14.0, 15.0, 15.5, 16.5),
        (16.0, 17.0, 17.5, 18.5),
        (18.0, 19.0, 20.0, 21.0),
        (20.0, 21.0, 22.0, 24.0),
        (22.0, 23.0, 24.0, 26.0),
        (24.0, 25.0, 26.0, 28.0),
        (27.0, 28.0, 30.0, 32.0),
        (30.0, 31.0, 33.0, 35.0),
        (33.0, 34.0, 36.0, 38.0),
        (36.0, 37.0, 39.0, 42.0),
        (39.0, 40.0, 42.0, 45.0),
        (42.0, 43.0, 45.0, 48.0),
        (45.0, 46.0, 48.0, 52.0),
        (48.0, 50.0, 52.0, 56.0),
        (52.0, 54.0, 56.0, 62.0),
        (56.0, 58.0, 62.0, 66.0),
        (60.0, 62.0, 66.0, 70.0),
        (64.0, 66.0, 70.0, 74.0),
    ];
    &TABLE
}

/// The bolt sizes [`clearance_diameter`] knows, as `clearance` takes them (`M1.6` to `M64`), for a
/// size list in a dialog.
pub fn clearance_sizes() -> Vec<String> {
    clearance_table().iter().map(|r| format!("M{}", r.0)).collect()
}

/// The clearance table's row for a metric bolt size (`M4`, `m4`, `4` or `M4x0.7`). None outside it.
fn clearance_row(size: &str) -> Option<&'static (f64, f64, f64, f64)> {
    let t = size.trim().trim_start_matches(['M', 'm']);
    let d: f64 = t.split(['x', 'X']).next()?.trim().parse().ok()?;
    clearance_table().iter().find(|r| (r.0 - d).abs() < 1e-9)
}

/// A bolt size as the clearance table lists it ([`clearance_sizes`]: `M4`), for any way
/// `clearance` takes it. None outside the table.
pub fn clearance_size_name(size: &str) -> Option<String> {
    clearance_row(size).map(|r| format!("M{}", r.0))
}

/// ISO 273 clearance hole diameter (mm) for a metric bolt size (`M4`, or `M4x0.7` with the pitch)
/// and a fit: `close`, `normal` or `loose` (`fine`, `medium`, `coarse` are older names). `None` for
/// a size or fit outside the table.
pub fn clearance_diameter(size: &str, fit: &str) -> Option<f64> {
    let row = clearance_row(size)?;
    match fit {
        "close" | "fine" => Some(row.1),
        "normal" | "medium" => Some(row.2),
        "loose" | "coarse" => Some(row.3),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn iso273_values_are_unchanged() {
        for (size, hole) in [("M4", 4.5), ("M12", 13.5), ("M20", 22.0)] {
            assert_eq!(super::clearance_diameter(size, "normal"), Some(hole), "{size}");
        }
        let sizes = super::clearance_sizes();
        assert_eq!((sizes.len(), sizes.first().map(String::as_str), sizes.last().map(String::as_str)), (30, Some("M1.6"), Some("M64")));
    }
}
