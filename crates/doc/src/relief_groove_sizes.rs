//! Relief grooves (#36469): the sizes of ISO 18388:2016, table 1, and table 3's least chamfer of the hub that
//! sits against the shoulder. Millimetres throughout. Where the numbers come from, and what is left out, is in
//! docs/relief-grooves.md. DIN 509 is the name most drawings use for these grooves: its 2006 edition, which the
//! standard was built on, is withdrawn, and DIN EN ISO 18388 replaced it with the same forms and sizes.
//!
//! Forms E and F share their sizes: F only adds the recess in the shoulder's face, `t2` deep, whose height `g`
//! the table gives for information. Forms G and H, the shapes of turning inserts, have sizes of their own. Each
//! size is in one of the table's two columns: shafts under normal loads, and shafts under higher fatigue loads.
//!
//! A size is for shafts over its first diameter and up to and including its second, so an 18 mm shaft takes
//! the 0.4 x 0.2 groove and a shaft a hair over 18 mm the 0.8 x 0.3 one. The largest size of a column has no
//! upper diameter: the table says "over 80 mm" (normal loads) and "over 125 mm" (higher fatigue loads). A
//! diameter two sizes are for takes the one with a series 1 radius, which the standard prefers; a diameter
//! between two rows is never interpolated.

use crate::relief_groove::{GrooveForm, GrooveLoad};

#[cfg(test)]
#[path = "relief_groove_sizes_tests.rs"]
mod tests;

/// The standard the sizes come from, with its edition (#40773).
pub const STANDARD: &str = "ISO 18388:2016";

/// The forms a size is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeForms {
    /// Forms E and F, which share their sizes.
    EAndF,
    /// Form G.
    G,
    /// Form H.
    H,
}

/// One size of relief groove.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrooveSize {
    /// The radius by the depth, as the size is called (`0.8x0.3`).
    pub name: &'static str,
    /// The forms it is for.
    pub forms: SizeForms,
    /// The table's column it is in.
    pub load: GrooveLoad,
    /// Its radius's series: 1, which the standard prefers, or 2.
    pub series: u8,
    /// The size is for shafts over this diameter (mm).
    pub over: f64,
    /// ...up to and including this diameter (mm); none for the largest size of a column.
    pub up_to: Option<f64>,
    /// The radius r of the groove's round.
    pub radius: f64,
    /// The depth t1 of the groove under the shaft's round face.
    pub depth: f64,
    /// The width f along the axis (for G and H, what the insert's shape comes to, for information).
    pub width: f64,
    /// The height g of the recess in the shoulder's face, for information (F, G and H).
    pub face_height: f64,
    /// The depth t2 of the recess in the shoulder's face (F, G and H).
    pub face_depth: f64,
    /// Table 3: the least chamfer of the mating hub (mm), for E and for F; a G or H size has one, given twice.
    pub mating: [f64; 2],
}

impl GrooveSize {
    /// Whether the size is for a shaft of diameter `d`.
    #[must_use]
    pub fn fits(&self, d: f64) -> bool {
        d > self.over && self.up_to.is_none_or(|up| d <= up)
    }

    /// Whether the size is for the form `form`.
    #[must_use]
    pub fn takes(&self, form: GrooveForm) -> bool {
        matches!(
            (self.forms, form),
            (SizeForms::EAndF, GrooveForm::E | GrooveForm::F) | (SizeForms::G, GrooveForm::G) | (SizeForms::H, GrooveForm::H)
        )
    }

    /// The size as a drawing writes it: `0.8 x 0.3`.
    #[must_use]
    pub fn label(&self) -> String {
        self.name.replace('x', " x ")
    }

    /// Table 3's least chamfer of the hub that sits against a groove of this size in the form `form`.
    #[must_use]
    pub fn mating_chamfer(&self, form: GrooveForm) -> f64 {
        let [first, f] = self.mating;
        if form == GrooveForm::F { f } else { first }
    }

    /// The diameters the size is for, in words: `over 18 mm and up to 80 mm`, or `over 80 mm`.
    #[must_use]
    pub fn range_words(&self) -> String {
        match self.up_to {
            Some(up) => format!("over {} mm and up to {} mm", crate::eval::show_mm(self.over), crate::eval::show_mm(up)),
            None => format!("over {} mm", crate::eval::show_mm(self.over)),
        }
    }
}

/// One size of forms E and F: its name, column, series and diameters; r, t1 and f; g and t2; table 3's chamfers
/// for E and for F.
const fn ef(
    name: &'static str,
    load: GrooveLoad,
    series: u8,
    over: f64,
    up_to: Option<f64>,
    radius: f64,
    depth: f64,
    width: f64,
    face_height: f64,
    face_depth: f64,
    mating: [f64; 2],
) -> GrooveSize {
    GrooveSize { name, forms: SizeForms::EAndF, load, series, over, up_to, radius, depth, width, face_height, face_depth, mating }
}

/// One size of form G or H: its name, forms, column and diameters; r, t1 and t2; f and g; table 3's chamfer.
/// Their radii are of series 1.
const fn gh(
    name: &'static str,
    forms: SizeForms,
    load: GrooveLoad,
    over: f64,
    up_to: f64,
    radius: f64,
    depth: f64,
    face_depth: f64,
    width: f64,
    face_height: f64,
    mating: f64,
) -> GrooveSize {
    GrooveSize { name, forms, load, series: 1, over, up_to: Some(up_to), radius, depth, width, face_height, face_depth, mating: [mating, mating] }
}

const NORMAL: GrooveLoad = GrooveLoad::Normal;
const FATIGUE: GrooveLoad = GrooveLoad::Fatigue;

/// Every size: forms E and F under normal loads, then under higher fatigue loads, each by diameter; then G and H.
const TABLE: &[GrooveSize] = &[
    ef("0.2x0.1", NORMAL, 2, 1.6, Some(3.0), 0.2, 0.1, 1.0, 0.9, 0.1, [0.2, 0.0]),
    ef("0.4x0.2", NORMAL, 1, 3.0, Some(18.0), 0.4, 0.2, 2.0, 1.1, 0.1, [0.3, 0.0]),
    ef("0.6x0.2", NORMAL, 2, 10.0, Some(18.0), 0.6, 0.2, 2.0, 1.4, 0.1, [0.5, 0.15]),
    ef("0.6x0.3", NORMAL, 2, 18.0, Some(80.0), 0.6, 0.3, 2.5, 2.1, 0.2, [0.4, 0.0]),
    ef("0.8x0.3", NORMAL, 1, 18.0, Some(80.0), 0.8, 0.3, 2.5, 2.3, 0.2, [0.6, 0.05]),
    ef("1x0.4", NORMAL, 2, 80.0, None, 1.0, 0.4, 4.0, 3.2, 0.3, [0.7, 0.0]),
    ef("1.2x0.4", NORMAL, 1, 80.0, None, 1.2, 0.4, 4.0, 3.4, 0.3, [0.9, 0.1]),
    ef("1x0.2", FATIGUE, 2, 18.0, Some(50.0), 1.0, 0.2, 2.5, 1.8, 0.1, [0.9, 0.45]),
    ef("1.2x0.2", FATIGUE, 1, 18.0, Some(50.0), 1.2, 0.2, 2.5, 2.0, 0.1, [1.1, 0.6]),
    ef("1.6x0.3", FATIGUE, 1, 50.0, Some(80.0), 1.6, 0.3, 4.0, 3.1, 0.2, [1.4, 0.6]),
    ef("2.5x0.4", FATIGUE, 1, 80.0, Some(125.0), 2.5, 0.4, 5.0, 4.8, 0.3, [2.2, 1.0]),
    ef("4x0.5", FATIGUE, 1, 125.0, None, 4.0, 0.5, 7.0, 6.4, 0.3, [3.6, 2.1]),
    gh("0.4x0.2", SizeForms::G, NORMAL, 3.0, 18.0, 0.4, 0.2, 0.2, 0.9, 1.1, 0.0),
    gh("0.8x0.3", SizeForms::H, NORMAL, 18.0, 80.0, 0.8, 0.3, 0.05, 2.0, 1.1, 0.35),
    gh("1.2x0.3", SizeForms::H, FATIGUE, 18.0, 50.0, 1.2, 0.3, 0.05, 2.4, 1.5, 0.65),
];

/// Every size, as [`TABLE`] lists them.
#[must_use]
pub fn groove_sizes() -> &'static [GrooveSize] {
    TABLE
}

/// The sizes of the form `form`.
pub fn sizes_of(form: GrooveForm) -> impl Iterator<Item = &'static GrooveSize> {
    TABLE.iter().filter(move |s| s.takes(form))
}

/// The size of the form `form` in the column `load` for a shaft of diameter `d` (mm): of series 1 where there is
/// one. None for a diameter no size of that form and column is for, or one that is not a number.
#[must_use]
pub fn for_diameter(form: GrooveForm, load: GrooveLoad, d: f64) -> Option<GrooveSize> {
    if !d.is_finite() {
        return None;
    }
    sizes_of(form).filter(|s| s.load == load && s.fits(d)).min_by_key(|s| s.series).copied()
}

/// The size of the form `form` whose radius is `radius` and depth `depth` (mm). None where the form has none.
#[must_use]
pub fn by_numbers(form: GrooveForm, radius: f64, depth: f64) -> Option<GrooveSize> {
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-9;
    sizes_of(form).find(|s| same(s.radius, radius) && same(s.depth, depth)).copied()
}

/// A size's name read: its radius and depth (`0.6x0.3`, `0.6 x 0.3`, `0,6 x 0,3`, with `x`, `X` or `×`), after
/// the form's letter where one is given (`F 0.6 x 0.3`), and the standard's name before them where it is
/// (`DIN 509 - F 0.6 x 0.3`, `ISO 18388 - F 0.6 x 0.3`). None for text that is not such a name.
#[must_use]
pub fn read_name(name: &str) -> Option<(Option<GrooveForm>, f64, f64)> {
    let text: String = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            'x' | 'X' | '×' => 'x',
            ',' => '.',
            other => other.to_ascii_uppercase(),
        })
        .collect();
    let text = ["DIN509-", "ISO18388-"].iter().find_map(|p| text.strip_prefix(*p)).unwrap_or(text.as_str());
    let letter = match text.chars().next()? {
        'E' => Some(GrooveForm::E),
        'F' => Some(GrooveForm::F),
        'G' => Some(GrooveForm::G),
        'H' => Some(GrooveForm::H),
        _ => None,
    };
    let numbers = if letter.is_some() { text.get(1..)? } else { text };
    let (radius, depth) = numbers.split_once('x')?;
    let (radius, depth) = (radius.parse::<f64>().ok()?, depth.parse::<f64>().ok()?);
    (radius.is_finite() && depth.is_finite()).then_some((letter, radius, depth))
}
