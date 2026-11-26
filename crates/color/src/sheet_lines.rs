//! The colours a drawing sheet draws each kind of line in (#18989).

/// A drawing sheet's colour for each kind of line beside its one ink, as sRGB bytes: hidden lines
/// magenta, centre lines red, dimension and leader lines green, their words blue (Cam's pick on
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
}
