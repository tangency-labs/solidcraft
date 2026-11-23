//! The colours a drawing sheet draws each kind of line in (#18989).

/// A drawing sheet's colour for each kind of line beside its one ink, as sRGB bytes. The line type
/// (ISO 128-20: dashed, chain, continuous) still tells each kind apart; the colour is a second cue.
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
        SheetLines { hidden: [0xB4, 0x13, 0x9E], centre: [0xC6, 0x28, 0x28], line: [0x16, 0x7A, 0x36], text: [0x1D, 0x4F, 0xC4] };
    /// On the dark sheet, on screen only.
    pub const DARK: SheetLines =
        SheetLines { hidden: [0xF2, 0x7A, 0xE6], centre: [0xFF, 0x8A, 0x80], line: [0x6F, 0xD3, 0x8A], text: [0x8A, 0xB4, 0xFF] };

    /// Hidden, centre, line and text, in that order.
    pub const fn all(self) -> [[u8; 3]; 4] {
        [self.hidden, self.centre, self.line, self.text]
    }
}
