//! Parallel keys (#37696): the sizes of DIN 6885-1, the same series as ISO/R 773 and BS 4235-1, for
//! shafts over 6 mm and up to 500 mm. A size gives the key's width and height, how deep its seat is cut
//! into the shaft (the keyseat) and into the hub (the keyway), the lengths a key of that size is made in,
//! and the radius the bottom of either slot may have. Millimetres throughout. Where the numbers come from,
//! and what is left out, is in docs/parallel-keys.md. This is the only table of key sizes in the app: a
//! window that needs a key's slot for a bore reads it here.
//!
//! A row is for shafts over its first diameter and up to and including its second, so a 22 mm shaft takes
//! a 6x6 key and a shaft a hair over 22 mm an 8x7 key. A diameter between two rows is never interpolated.
//! The table has nothing to say about a shaft of 6 mm or less, over 500 mm, or of a diameter that is not a
//! number.

#[cfg(test)]
#[path = "key_sizes_tests.rs"]
mod tests;

/// The name of the standard the sizes come from.
pub const STANDARD: &str = "DIN 6885-1";

/// One size of parallel key, with the slots it sits in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeySize {
    /// The key's width by its height, as the size is called (`8x7`).
    pub name: &'static str,
    /// The size is for shafts over this diameter (mm).
    pub over: f64,
    /// ...up to and including this diameter (mm).
    pub up_to: f64,
    /// The key's width, b: the width of the keyseat and of the keyway (mm).
    pub width: f64,
    /// The key's height, h (mm).
    pub height: f64,
    /// How deep the keyseat is cut into the shaft, t1, from the shaft's surface (mm).
    pub shaft_depth: f64,
    /// How deep the keyway is cut into the hub, t2, from the bore, for a key that leaves a clearance over
    /// its back (mm).
    pub hub_depth: f64,
    /// The smaller t2 of a key driven in tight, with an interference over its back (mm).
    pub hub_depth_interference: f64,
    /// The shortest and the longest key of this size (mm), as the standard gives them up to 130 mm
    /// shafts; None for the larger sizes.
    pub length: Option<(f64, f64)>,
    /// The least and the most radius at the bottom of the keyseat and of the keyway (mm).
    pub root_radius: (f64, f64),
}

impl KeySize {
    /// Whether the size is for a shaft of diameter `d`.
    #[must_use]
    pub fn fits(&self, d: f64) -> bool {
        d > self.over && d <= self.up_to
    }
}

/// One row of the table: the shafts it is for, the key, the depths of its slots, its lengths and the radius
/// at the bottom of its slots.
const fn row(
    over: f64,
    up_to: f64,
    name: &'static str,
    width: f64,
    height: f64,
    shaft_depth: f64,
    hub_depth: f64,
    hub_depth_interference: f64,
    length: Option<(f64, f64)>,
    root_radius: (f64, f64),
) -> KeySize {
    KeySize { name, over, up_to, width, height, shaft_depth, hub_depth, hub_depth_interference, length, root_radius }
}

/// Every size, from the smallest shaft to the largest.
const TABLE: &[KeySize] = &[
    row(6.0, 8.0, "2x2", 2.0, 2.0, 1.2, 1.0, 0.5, Some((6.0, 20.0)), (0.08, 0.16)),
    row(8.0, 10.0, "3x3", 3.0, 3.0, 1.8, 1.4, 0.9, Some((6.0, 36.0)), (0.08, 0.16)),
    row(10.0, 12.0, "4x4", 4.0, 4.0, 2.5, 1.8, 1.2, Some((8.0, 45.0)), (0.16, 0.25)),
    row(12.0, 17.0, "5x5", 5.0, 5.0, 3.0, 2.3, 1.7, Some((10.0, 56.0)), (0.16, 0.25)),
    row(17.0, 22.0, "6x6", 6.0, 6.0, 3.5, 2.8, 2.2, Some((14.0, 70.0)), (0.25, 0.4)),
    row(22.0, 30.0, "8x7", 8.0, 7.0, 4.0, 3.3, 2.4, Some((18.0, 90.0)), (0.25, 0.4)),
    row(30.0, 38.0, "10x8", 10.0, 8.0, 5.0, 3.3, 2.4, Some((20.0, 110.0)), (0.25, 0.4)),
    row(38.0, 44.0, "12x8", 12.0, 8.0, 5.0, 3.3, 2.4, Some((28.0, 140.0)), (0.25, 0.4)),
    row(44.0, 50.0, "14x9", 14.0, 9.0, 5.5, 3.8, 2.9, Some((36.0, 160.0)), (0.4, 0.6)),
    row(50.0, 58.0, "16x10", 16.0, 10.0, 6.0, 4.3, 3.4, Some((45.0, 180.0)), (0.4, 0.6)),
    row(58.0, 65.0, "18x11", 18.0, 11.0, 7.0, 4.4, 3.4, Some((50.0, 200.0)), (0.4, 0.6)),
    row(65.0, 75.0, "20x12", 20.0, 12.0, 7.5, 4.9, 3.9, Some((56.0, 220.0)), (0.4, 0.6)),
    row(75.0, 85.0, "22x14", 22.0, 14.0, 9.0, 5.4, 4.4, Some((63.0, 250.0)), (0.7, 1.0)),
    row(85.0, 95.0, "25x14", 25.0, 14.0, 9.0, 5.4, 4.4, Some((70.0, 280.0)), (0.7, 1.0)),
    row(95.0, 110.0, "28x16", 28.0, 16.0, 10.0, 6.4, 5.4, Some((80.0, 320.0)), (0.7, 1.0)),
    row(110.0, 130.0, "32x18", 32.0, 18.0, 11.0, 7.4, 6.4, Some((90.0, 360.0)), (0.7, 1.0)),
    row(130.0, 150.0, "36x20", 36.0, 20.0, 12.0, 8.4, 7.1, None, (1.2, 1.6)),
    row(150.0, 170.0, "40x22", 40.0, 22.0, 13.0, 9.4, 8.1, None, (1.2, 1.6)),
    row(170.0, 200.0, "45x25", 45.0, 25.0, 15.0, 10.4, 9.1, None, (1.2, 1.6)),
    row(200.0, 230.0, "50x28", 50.0, 28.0, 17.0, 11.4, 10.1, None, (1.2, 1.6)),
    row(230.0, 260.0, "56x32", 56.0, 32.0, 20.0, 12.4, 11.1, None, (2.0, 2.5)),
    row(260.0, 290.0, "63x32", 63.0, 32.0, 20.0, 12.4, 11.1, None, (2.0, 2.5)),
    row(290.0, 330.0, "70x36", 70.0, 36.0, 22.0, 14.4, 13.1, None, (2.0, 2.5)),
    row(330.0, 380.0, "80x40", 80.0, 40.0, 25.0, 15.4, 14.1, None, (2.0, 2.5)),
    row(380.0, 440.0, "90x45", 90.0, 45.0, 28.0, 17.4, 16.1, None, (2.0, 2.5)),
    row(440.0, 500.0, "100x50", 100.0, 50.0, 31.0, 19.5, 18.1, None, (2.0, 2.5)),
];

/// The lengths parallel keys are made in (mm), shortest first.
pub const LENGTHS: &[f64] = &[
    6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 25.0, 28.0, 32.0, 36.0, 40.0, 45.0, 50.0, 56.0, 63.0, 70.0, 80.0, 90.0, 100.0, 110.0, 125.0,
    140.0, 160.0, 180.0, 200.0, 220.0, 250.0, 280.0, 320.0, 360.0, 400.0,
];

/// Every size, from the smallest shaft to the largest.
#[must_use]
pub fn key_sizes() -> &'static [KeySize] {
    TABLE
}

/// The size for a shaft of diameter `d` (mm). None for a shaft of 6 mm or less, over 500 mm, or a diameter
/// that is not a number.
#[must_use]
pub fn for_diameter(d: f64) -> Option<KeySize> {
    if !d.is_finite() {
        return None;
    }
    TABLE.iter().find(|k| k.fits(d)).copied()
}

/// The size called `name`: its width by its height (`8x7`), with an `x` or `×` between them, in either case
/// and with or without spaces (`8 x 7`). None for a name the table does not have.
#[must_use]
pub fn by_name(name: &str) -> Option<KeySize> {
    let written: String = name.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '×' || c == 'X' { 'x' } else { c }).collect();
    TABLE.iter().find(|k| k.name == written).copied()
}

/// The length a key of `size` is made in that is nearest `length` (mm), among those of the size's own range;
/// the shorter of two as near. None for a size whose range the standard does not give, or a length that is
/// not a number.
#[must_use]
pub fn nearest_length(size: &KeySize, length: f64) -> Option<f64> {
    let (least, most) = size.length?;
    if !length.is_finite() {
        return None;
    }
    LENGTHS
        .iter()
        .copied()
        .filter(|l| (least..=most).contains(l))
        .min_by(|a, b| (a - length).abs().total_cmp(&(b - length).abs()).then_with(|| a.total_cmp(b)))
}

/// Whether `length` (mm) is one of the lengths keys are made in, to a millionth of a millimetre.
#[must_use]
pub fn is_made_length(length: f64) -> bool {
    LENGTHS.iter().any(|l| (l - length).abs() <= 1e-6)
}
