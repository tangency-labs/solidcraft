//! ISO 273's clearance holes for metric bolts (#17948): the size `solid.hole`'s `clearance` drills
//! for a bolt and a fit, and the size a hole whose bolt is a text parameter comes to on every
//! rebuild (#36051). And Eurocode 5's holes for countersunk wood screws (#25113).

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

/// The DIN 7997 countersunk wood screws a hole can be made for, by diameter (mm): the sizes Insert
/// Part's wood screws have.
const WOOD_SCREWS: &[f64] = &[3.0, 3.5, 4.0, 4.5, 5.0, 6.0];

/// The wood screw sizes as `clearance` takes them (`DIN 7997 4`), for a size list in a dialog.
pub fn wood_screw_sizes() -> Vec<String> {
    WOOD_SCREWS.iter().map(|d| format!("DIN 7997 {d}")).collect()
}

/// What follows the standard in a wood screw's size (`4x40` of `DIN 7997 4x40`; `wood_screw 4`, by
/// the name Insert Part has for them, too). None for a size of another kind.
pub fn wood_screw_text(size: &str) -> Option<&str> {
    let size = size.trim();
    ["DIN 7997", "wood_screw"].into_iter().find_map(|name| {
        let (head, rest) = (size.get(..name.len())?, size.get(name.len()..)?);
        (head.eq_ignore_ascii_case(name) && (rest.is_empty() || rest.starts_with(char::is_whitespace))).then_some(rest.trim())
    })
}

/// The diameter (mm) of the DIN 7997 wood screw a size names (`DIN 7997 4`, `DIN 7997 4x40` with
/// its length). None for a size of another kind, or one the list lacks.
pub fn wood_screw_diameter(size: &str) -> Option<f64> {
    let d: f64 = wood_screw_text(size)?.split(['x', 'X']).next()?.trim().parse().ok()?;
    WOOD_SCREWS.iter().copied().find(|s| (s - d).abs() < 1e-9)
}

/// The hole for a wood screw `d` mm in diameter, as Eurocode 5 pre-drills it (EN 1995-1-1,
/// 10.4.5): as wide as the shank where the screw passes through (`normal`), and 70 % of that where
/// its thread bites (`pilot`). The code has no close or loose fit.
fn wood_screw_hole(d: f64, fit: &str) -> Option<f64> {
    match fit {
        "normal" | "medium" => Some(d),
        "pilot" => Some((d * 70.0).round() / 100.0),
        _ => None,
    }
}

/// The clearance table's row for a metric bolt size (`M4`, `m4`, `4`, `M4x0.7`, or anything after
/// the size and an `x`, as `M4x0.7-6H`). None outside it.
fn clearance_row(size: &str) -> Option<&'static (f64, f64, f64, f64)> {
    let t = size.trim().trim_start_matches(['M', 'm']);
    let d: f64 = t.split(['x', 'X']).next()?.trim().parse().ok()?;
    clearance_table().iter().find(|r| (r.0 - d).abs() < 1e-9)
}

/// A bolt size as the clearance table lists it ([`clearance_sizes`]: `M4`), for any way
/// `clearance` takes it, or a wood screw's ([`wood_screw_sizes`]). None for any other.
pub fn clearance_size_name(size: &str) -> Option<String> {
    if let Some(d) = wood_screw_diameter(size) {
        return Some(format!("DIN 7997 {d}"));
    }
    clearance_row(size).map(|r| format!("M{}", r.0))
}

/// Whether a clearance hole's bolt size is written out (`M4`, `M4x0.7-6H`, or `M7`, which the
/// table lacks), not a text parameter or words expression that comes to one (#36051): a size the
/// table or the thread service reads is the size itself, whatever parameter shares its name, as a
/// thread's designation is, and so is one with its length (`M6x1x20`). A parameter's name with no
/// pitch after its `x` (`M4x_size`) is none. A wood screw's size names its standard, so it is one.
pub fn is_written_size(size: &str) -> bool {
    let size = size.trim();
    let pitch = size.split_once(['x', 'X']).map(|(_, p)| p);
    let named = crate::expr::is_name_shaped(size) && pitch.is_some_and(|p| !p.chars().all(|c| c.is_ascii_digit() || matches!(c, 'x' | 'X')));
    wood_screw_text(size).is_some() || (clearance_row(size).is_some() && !named) || crate::read_thread(size).is_ok()
}

/// ISO 273 clearance hole diameter (mm) for a metric bolt size (`M4`, or `M4x0.7` with the pitch)
/// and a fit: `close`, `normal` or `loose` (`fine`, `medium`, `coarse` are older names). For a wood
/// screw (`DIN 7997 4`), Eurocode 5's hole: `normal` where it passes through, `pilot` where its
/// thread bites. `None` for a size or fit outside the tables.
pub fn clearance_diameter(size: &str, fit: &str) -> Option<f64> {
    if let Some(d) = wood_screw_diameter(size) {
        return wood_screw_hole(d, fit);
    }
    let row = clearance_row(size)?;
    match fit {
        "close" | "fine" => Some(row.1),
        "normal" | "medium" => Some(row.2),
        "loose" | "coarse" => Some(row.3),
        _ => None,
    }
}
