//! The colours a drawing sheet draws each kind of line in (#18989).

/// A drawing sheet's colour for each kind of line beside its one ink, as sRGB bytes: hidden lines
/// magenta, centre lines red, dimension and leader lines green, their words blue (option 1 on
/// #18989). Each set stays apart from its ink and paper for every colour vision mode, so no mode
/// changes it (`colour_vision_tests`). The line type (ISO 128-20: dashed, chain, continuous) still
/// tells each kind apart; the colour is a second cue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetLines {
    /// Hidden lines (dashed).
    pub hidden: [u8; 3],
    /// Centre lines and other chain lines, such as a flat pattern's bend lines.
    pub centre: [u8; 3],
    /// Dimension, extension and leader lines, arrowheads and a balloon's circle.
    pub line: [u8; 3],
    /// The words and numbers of dimensions, notes, balloons and view labels.
    pub text: [u8; 3],
}

impl SheetLines {
    /// On white paper: on screen, and in every file exported on it.
    pub const LIGHT: SheetLines =
        SheetLines { hidden: [0xA1, 0x00, 0x78], centre: [0xFC, 0x34, 0x1C], line: [0x30, 0x8F, 0x5F], text: [0x20, 0x3F, 0xDE] };
    /// On the dark sheet, on screen only.
    pub const DARK: SheetLines =
        SheetLines { hidden: [0xE0, 0x6C, 0xB6], centre: [0xF8, 0x18, 0x2C], line: [0x69, 0xFD, 0xA8], text: [0x83, 0xAD, 0xFD] };

    /// Hidden, centre, line and text, in that order.
    pub const fn all(self) -> [[u8; 3]; 4] {
        [self.hidden, self.centre, self.line, self.text]
    }

    /// This set with each colour in `chosen` (hidden, centre, line, text, as [`Self::all`]) in place
    /// of its own: a person's own colours over a theme's set or this one.
    pub fn with(self, chosen: [Option<[u8; 3]>; 4]) -> SheetLines {
        let [hidden, centre, line, text] = chosen;
        SheetLines {
            hidden: hidden.unwrap_or(self.hidden),
            centre: centre.unwrap_or(self.centre),
            line: line.unwrap_or(self.line),
            text: text.unwrap_or(self.text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SheetLines;

    /// Each chosen colour replaces its own kind's and no other's; none chosen leaves the set as it is.
    #[test]
    fn a_chosen_colour_replaces_only_its_own_kind() {
        let base = SheetLines::LIGHT;
        assert_eq!(base.with([None; 4]), base);
        let mine = [0x12, 0x34, 0x56];
        for kind in 0..4 {
            let mut chosen = [None; 4];
            chosen[kind] = Some(mine);
            let mut want = base.all();
            want[kind] = mine;
            assert_eq!(base.with(chosen).all(), want, "kind {kind}");
        }
    }
}
