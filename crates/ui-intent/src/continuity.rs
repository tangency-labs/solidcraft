//! The one continuity picker's table and form fields. Every feature that meets or matches
//! neighbouring geometry at a continuity (Patch, Blend, Boundary, Match, Loft, Fillet, Extend, a
//! sketch bridge curve, ...) chooses it with this control, so people learn it once: the same words,
//! the same order, the same hover text. The fields are portable form fields, so a tool body builds
//! them without desktop widgets; `ui_kit::continuity` re-exports this module and adds the desktop
//! row and the translated hover text.
//!
//! A level is the number of derivatives shared across the seam, 0 (G0) to 4 (G4). Its label is the
//! friendly name with the code after it, "Curvature (G2)" (a catalog key); its hover line says what
//! it means. A feature passes the run of levels it builds exactly ([`Levels`]); the others are not
//! shown at all, never greyed out. A command and a design store the level as its word, `g0` ...
//! `g4` ([`word`], [`parse`]).

use crate::form::Field;

/// The highest level any construction can build: G4.
pub const HIGHEST: usize = 4;

/// One row of the table: what a level is called where.
struct Row {
    /// The word a command parameter and a design use.
    word: &'static str,
    /// The control's label: the friendly name, then the code.
    label: &'static str,
    /// The message id of its hover line.
    tip: &'static str,
}

/// The one table of levels, indexed by level (G0 first).
const ROWS: [Row; HIGHEST + 1] = [
    Row { word: "g0", label: "Position (G0)", tip: "ui.continuity_position_tip" },
    Row { word: "g1", label: "Tangent (G1)", tip: "ui.continuity_tangent_tip" },
    Row { word: "g2", label: "Curvature (G2)", tip: "ui.continuity_curvature_tip" },
    Row { word: "g3", label: "Curvature change (G3)", tip: "ui.continuity_curvature_change_tip" },
    Row { word: "g4", label: "Smooth curvature change (G4)", tip: "ui.continuity_smooth_curvature_change_tip" },
];

/// Every label, G0 first, so a run of levels is a slice of it.
const LABELS: [&str; HIGHEST + 1] = [ROWS[0].label, ROWS[1].label, ROWS[2].label, ROWS[3].label, ROWS[4].label];

/// The label of `level` ("Curvature (G2)"), a catalog key; the highest level past G4.
pub fn label(level: usize) -> &'static str {
    row(level).label
}

/// The message id of the hover line of `level`, which names its code.
pub fn tip_id(level: usize) -> &'static str {
    row(level).tip
}

/// The word a command and a design use for `level`: `g0` ... `g4`.
pub fn word(level: usize) -> &'static str {
    row(level).word
}

/// The level of a word (`g0` ... `g4`, either case, blanks ignored); `None` for anything else.
pub fn parse(word: &str) -> Option<usize> {
    let word = word.trim();
    ROWS.iter().position(|row| row.word.eq_ignore_ascii_case(word))
}

fn row(level: usize) -> &'static Row {
    &ROWS[level.min(HIGHEST)]
}

/// The levels a feature offers: every level from `lowest` to `highest`, as the constructions
/// build them. Levels outside the run are hidden.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Levels {
    lowest: usize,
    highest: usize,
}

impl Levels {
    /// The levels `lowest` to `highest` (both clamped to G4; a reversed run is one level).
    pub const fn new(lowest: usize, highest: usize) -> Self {
        let highest = if highest > HIGHEST { HIGHEST } else { highest };
        let lowest = if lowest > highest { highest } else { lowest };
        Self { lowest, highest }
    }

    /// The lowest level offered.
    pub fn lowest(self) -> usize {
        self.lowest
    }

    /// The highest level offered.
    pub fn highest(self) -> usize {
        self.highest
    }

    /// Whether `level` is offered.
    pub fn contains(self, level: usize) -> bool {
        (self.lowest..=self.highest).contains(&level)
    }

    /// The offered levels, lowest first.
    pub fn iter(self) -> impl Iterator<Item = usize> {
        self.lowest..=self.highest
    }

    /// The labels of the offered levels, lowest first: the control's options.
    pub fn labels(self) -> &'static [&'static str] {
        &LABELS[self.lowest..=self.highest]
    }

    /// The hover text: one line per offered level, each its message translated by `tr`, then
    /// `note`, a feature's own line, when there is one.
    pub fn help(self, tr: impl Fn(&str) -> String, note: Option<&str>) -> String {
        let mut lines: Vec<String> = self.iter().map(|level| tr(tip_id(level))).collect();
        lines.extend(note.filter(|note| !note.is_empty()).map(str::to_string));
        lines.join("\n")
    }

    /// The option index of `level`; a level not offered shows the lowest.
    pub fn index(self, level: usize) -> usize {
        if self.contains(level) { level - self.lowest } else { 0 }
    }

    /// The level at option `index`, the highest past the end.
    pub fn at(self, index: usize) -> usize {
        self.lowest + index.min(self.highest - self.lowest)
    }
}

/// The continuity choice as a form field, for a tool body or any form host: `present` shows the
/// field (`|field| render(host, [field])`) and its result is returned. `level` is the chosen level
/// and becomes what was picked; a level the feature does not offer shows, and becomes, the lowest.
/// `help` is the hover text ([`Levels::help`]). Tokens: `row, dropdown`.
pub fn field<R>(id: &str, label: &str, level: &mut usize, levels: Levels, help: &str, present: impl FnOnce(Field<'_>) -> R) -> R {
    let mut index = levels.index(*level);
    let out = present(Field::choice(id, label, &mut index, levels.labels()).with_help(help));
    *level = levels.at(index);
    out
}

/// [`field`] with a first option that is no level: the feature's own way of going on, such as
/// Extend's Natural (the surface itself, continued). `own` is its label, and `help` should start
/// with its hover line. `level` is `None` for it, else the level chosen. Tokens: `row, dropdown`.
pub fn field_with_own<R>(
    id: &str,
    label: &str,
    own: &str,
    level: &mut Option<usize>,
    levels: Levels,
    help: &str,
    present: impl FnOnce(Field<'_>) -> R,
) -> R {
    let options: Vec<&str> = std::iter::once(own).chain(levels.labels().iter().copied()).collect();
    let mut index = level.filter(|l| levels.contains(*l)).map_or(0, |l| levels.index(l) + 1);
    let out = present(Field::choice(id, label, &mut index, &options).with_help(help));
    *level = index.checked_sub(1).map(|i| levels.at(i));
    out
}

#[cfg(test)]
#[path = "continuity_tests.rs"]
mod tests;
