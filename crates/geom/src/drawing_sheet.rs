//! Drawing sheets: paper sizes, orientation and the drawing border, as data in sheet millimetres.
//!
//! A [`Sheet`] is a paper size and an orientation; [`Sheet::size_mm`] gives its size as it lies, the
//! sheet border running round it. A [`DrawingBorderProfile`] is the rule for the drawing border
//! inside the sheet border: the margins between the two, the drawing border's line width, the grid
//! of reference fields with their labels, and the centring and trimming marks.
//! [`DrawingBorderProfile::validate`] checks a profile on its own, as when one is read, and
//! [`DrawingBorderProfile::layout`] works it out for one sheet, so a new size regrows it. Nothing
//! here is frozen geometry or saved in a design: [`SheetLayout::paper`] gives a writer what it draws.
//!
//! Sheet coordinates are millimetres from the sheet's lower-left corner, x to the right and y up.
//! The drawing border's line is centred on [`SheetLayout::drawing_border`].
//!
//! [`DrawingBorderProfile::iso`] is the built-in profile, after ISO 5457: 10 mm margins all round,
//! a 0.7 mm drawing border, and 50 mm fields counted out from the sheet's centre lines, the corner
//! fields taking what is left. Rows are lettered from the top without I and O and columns numbered
//! from the left, on the sides [`LabelSides::Iso`] gives: the top and right of an A4 sheet, every
//! side of the others. The labels sit between the drawing border and the grid reference border,
//! 5 mm outside it. A centring mark runs across the whole margin, from the trimmed sheet's edge to
//! the drawing border, at each end of the sheet's centre lines, never into the drawing area.
//!
//! The rest of ISO 5457's border is a choice in the profile: the 20 mm filing margin on the left,
//! for drawings that get bound; centring marks that start at the grid reference border and reach
//! inside the drawing border (10 mm in the standard's figure); and a trimming mark at each corner, outside the grid reference border, of
//! two overlapping 10 x 5 mm rectangles. The built-in profile leaves the trimming marks out, as
//! they take a lot of ink.
//!
//! Zone-label height and strip width come from the border profile, with the legacy 3.5 mm
//! preferred label height when an older profile doesn't specify one.
//!
//! Sizes: ISO 216 A0 to A5, the elongated formats in GOST 2.301-68 table 2, Letter and Legal,
//! ANSI A to F (ASME Y14.1), architectural A to E and E1, and custom sizes up to [`MAX_SIDE_MM`]
//! a side. Title blocks sit on the drawing border ([`crate::title_block`]). ISO 5457's extra
//! centring marks for filming a sheet larger than A0 are not implemented.

use serde::{Deserialize, Serialize};

use crate::Aabb2;
/// The longest side a custom sheet may have, in millimetres: the paper scene's limit.
pub use crate::paper::MAX_SIDE_MM;
use crate::paper::{Group, Item, MAX_LINE_MM, ObjectKind};
use cad_values::{Loop2, Region2, Seg2, Vec2};

/// The most fields an equal division may cut each way.
pub const MAX_EQUAL_FIELDS: u32 = 200;
/// ISO 5457's filing margin: the left margin of a drawing that gets bound.
pub const FILING_MARGIN_MM: f64 = 20.0;
const MIN_FIELD_MM: f64 = 1.0;
const MAX_FIELD_MM: f64 = 1000.0;
/// The smallest drawing space the margins may leave, each way.
const MIN_DRAWING_SPACE_MM: f64 = 1.0;
/// A corner field shorter than this joins its neighbour, so rounding never leaves a sliver.
const SLIVER_MM: f64 = 1e-9;
const INCH: f64 = 25.4;

/// A standard paper size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperSize {
    A0,
    A1,
    A2,
    A3,
    A4,
    A5,
    Letter,
    Legal,
    AnsiA,
    AnsiB,
    AnsiC,
    AnsiD,
    AnsiE,
    AnsiF,
    ArchA,
    ArchB,
    ArchC,
    ArchD,
    ArchE,
    ArchE1,
    A0x2,
    A0x3,
    A1x3,
    A1x4,
    A2x3,
    A2x4,
    A2x5,
    A3x3,
    A3x4,
    A3x5,
    A3x6,
    A3x7,
    A4x3,
    A4x4,
    A4x5,
    A4x6,
    A4x7,
    A4x8,
    A4x9,
}

impl PaperSize {
    pub const ALL: [PaperSize; 39] = {
        use PaperSize::*;
        [
            A0, A1, A2, A3, A4, A5, Letter, Legal, AnsiA, AnsiB, AnsiC, AnsiD, AnsiE, AnsiF, ArchA, ArchB, ArchC, ArchD, ArchE, ArchE1, A0x2, A0x3,
            A1x3, A1x4, A2x3, A2x4, A2x5, A3x3, A3x4, A3x5, A3x6, A3x7, A4x3, A4x4, A4x5, A4x6, A4x7, A4x8, A4x9,
        ]
    };

    /// The 19 elongated formats in GOST 2.301-68, table 2.
    pub const GOST_EXTENDED: &[Self] = Self::ALL.split_at(20).1;

    /// The short and the long side, in millimetres (the US sizes from their inches).
    pub fn sides_mm(self) -> (f64, f64) {
        use PaperSize::*;
        let inches = |short: f64, long: f64| (short * INCH, long * INCH);
        match self {
            A0 => (841.0, 1189.0),
            A1 => (594.0, 841.0),
            A2 => (420.0, 594.0),
            A3 => (297.0, 420.0),
            A4 => (210.0, 297.0),
            A5 => (148.0, 210.0),
            Letter | AnsiA => inches(8.5, 11.0),
            Legal => inches(8.5, 14.0),
            AnsiB => inches(11.0, 17.0),
            AnsiC => inches(17.0, 22.0),
            AnsiD => inches(22.0, 34.0),
            AnsiE => inches(34.0, 44.0),
            AnsiF => inches(28.0, 40.0),
            ArchA => inches(9.0, 12.0),
            ArchB => inches(12.0, 18.0),
            ArchC => inches(18.0, 24.0),
            ArchD => inches(24.0, 36.0),
            ArchE => inches(36.0, 48.0),
            ArchE1 => inches(30.0, 42.0),
            A0x2 => (1189.0, 1682.0),
            A0x3 => (1189.0, 2523.0),
            A1x3 => (841.0, 1783.0),
            A1x4 => (841.0, 2378.0),
            A2x3 => (594.0, 1261.0),
            A2x4 => (594.0, 1682.0),
            A2x5 => (594.0, 2102.0),
            A3x3 => (420.0, 891.0),
            A3x4 => (420.0, 1189.0),
            A3x5 => (420.0, 1486.0),
            A3x6 => (420.0, 1783.0),
            A3x7 => (420.0, 2080.0),
            A4x3 => (297.0, 630.0),
            A4x4 => (297.0, 841.0),
            A4x5 => (297.0, 1051.0),
            A4x6 => (297.0, 1261.0),
            A4x7 => (297.0, 1471.0),
            A4x8 => (297.0, 1682.0),
            A4x9 => (297.0, 1892.0),
        }
    }
}

/// A sheet's size: a standard one or any other.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SheetSize {
    Standard(PaperSize),
    /// The two sides in either order; the orientation decides which lies across.
    Custom {
        sides_mm: [f64; 2],
    },
}

/// Which way the sheet lies. Landscape puts the long side across.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    #[default]
    Landscape,
    Portrait,
}

/// One sheet: its size and the way it lies (landscape when not given).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    pub size: SheetSize,
    #[serde(default)]
    pub orientation: Orientation,
}

/// The distances from the sheet border to the drawing border, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Margins {
    pub left_mm: f64,
    pub right_mm: f64,
    pub top_mm: f64,
    pub bottom_mm: f64,
}

impl Margins {
    /// Left, right, top and bottom.
    fn sides(self) -> [f64; 4] {
        [self.left_mm, self.right_mm, self.top_mm, self.bottom_mm]
    }
}

/// How the drawing border is cut into reference fields. Externally tagged (`"none"`,
/// `{"from_centre": {...}}`), as serde ignores extra fields on an internally tagged unit variant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GridRule {
    /// No reference fields.
    None,
    /// Fields of `field_mm` counted out from the sheet's centre lines, the corner fields taking
    /// what is left (ISO 5457, with 50 mm). Each way the larger half sets the count `n` (its
    /// length over `field_mm`, rounded, at least 1), and each half has `n` fields, or fewer where
    /// it is shorter.
    FromCentre { field_mm: f64 },
    /// The drawing border cut into equal fields.
    Equal { columns: u32, rows: u32 },
}

/// Sides of the drawing border.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sides {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl Sides {
    pub const ALL: Sides = Sides { top: true, bottom: true, left: true, right: true };
}

/// Which sides of the drawing border carry the field labels: a rule for any sheet, so a profile
/// made for one size labels another correctly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum LabelSides {
    /// ISO 5457's: the top and right of an A4 sheet (either way), every side of the others.
    Iso,
    /// The same sides on every sheet.
    Fixed(Sides),
}

impl LabelSides {
    /// The sides labelled on `sheet`.
    pub fn on(self, sheet: &Sheet) -> Sides {
        match self {
            LabelSides::Iso if matches!(sheet.size, SheetSize::Standard(PaperSize::A4)) => {
                Sides { top: true, bottom: false, left: false, right: true }
            }
            LabelSides::Iso => Sides::ALL,
            LabelSides::Fixed(sides) => sides,
        }
    }
}

/// The rule for a drawing border and the marks around it: worked out for each sheet by
/// [`DrawingBorderProfile::layout`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawingBorderProfile {
    pub margins: Margins,
    /// ISO 5457's filing margin: when on, the left margin is [`FILING_MARGIN_MM`] in place of
    /// `margins.left_mm`, which is kept for when it's off again. Off when not given.
    #[serde(default)]
    pub filing_margin: bool,
    /// The drawing border's line width; the centring marks are drawn in it too.
    pub drawing_border_line_mm: f64,
    /// GOST 2.104's additional columns along the left of the drawing border and its sheet format
    /// under the border. Off when not given.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gost_2_104: bool,
    pub grid: GridRule,
    /// Row letters skip I and O (they read as 1 and 0).
    pub skip_i_and_o: bool,
    pub label_sides: LabelSides,
    /// Whether the zone letters and numbers and the sheet size are printed (see
    /// [`SheetLayout::frame_labels`]). Off when not given, as a profile saved before had none.
    #[serde(default)]
    pub zone_labels: bool,
    /// How far outside the drawing border the grid reference border runs; the labels sit between
    /// the two.
    pub grid_border_mm: f64,
    /// Preferred cap height of the zone letters and numbers, in millimetres.
    #[serde(default = "default_zone_label_cap_mm", skip_serializing_if = "is_default_zone_label_cap_mm")]
    pub zone_label_cap_mm: f64,
    /// The labels are omitted when the strip cannot fit this height, in millimetres.
    #[serde(default = "default_zone_label_min_cap_mm", skip_serializing_if = "is_default_zone_label_min_cap_mm")]
    pub zone_label_min_cap_mm: f64,
    /// How far each centring mark reaches inside the drawing border, 0 to stop it on the drawing
    /// border, at most [`MAX_SIDE_MM`] (`None`: no centring marks).
    pub centring_mark_mm: Option<f64>,
    /// Where each centring mark starts outside the drawing border. The trimmed sheet's edge when not
    /// given.
    #[serde(default)]
    pub centring_mark_start: CentringMarkStart,
    /// The trimming mark's rectangles: their length along the sheet border, at most
    /// [`MAX_SIDE_MM`], and their width into the sheet, which must leave them outside the grid
    /// reference border (`None`: no trimming marks).
    pub trimming_mark_mm: Option<[f64; 2]>,
}

/// Where a centring mark starts, outside the drawing border.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CentringMarkStart {
    /// The trimmed sheet's edge, so the mark runs across the whole margin (the built-in sheet's).
    #[default]
    SheetEdge,
    /// The grid reference border, as ISO 5457's figure 5 draws it.
    GridBorder,
}

/// One reference field along its axis: `from_mm < to_mm` in sheet coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub from_mm: f64,
    pub to_mm: f64,
    pub label: String,
}

/// A sheet's drawing border and the marks around it, worked out: what a writer draws.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetLayout {
    pub sheet_border: Aabb2,
    pub drawing_border: Aabb2,
    pub drawing_border_line_mm: f64,
    /// Left to right, numbered from 1.
    pub columns: Vec<Field>,
    /// Top to bottom, lettered from A.
    pub rows: Vec<Field>,
    /// The sides labelled on this sheet.
    pub label_sides: Sides,
    /// Whether the profile prints the zone labels and the sheet size ([`Self::frame_labels`]).
    pub zone_labels: bool,
    /// Whether the frame is GOST 2.104's: its left columns and the format under the border.
    pub gost_2_104: bool,
    /// The sheet's size as its label writes it: `A3`, `Letter`, `210 x 297 mm`.
    pub size_label: String,
    pub grid_border: Aabb2,
    pub(crate) zone_label_cap_mm: f64,
    pub(crate) zone_label_min_cap_mm: f64,
    /// Bottom, top, left and right: each from the grid reference border to the drawing border, or
    /// as far inside it as the profile asks.
    pub centring_marks: Vec<[Vec2; 2]>,
    /// Filled rectangles, two at each corner of the sheet.
    pub trimming_marks: Vec<Aabb2>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("drawing sheet: {0}")]
pub struct Invalid(pub &'static str);

type Result<T> = std::result::Result<T, Invalid>;

fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition { Ok(()) } else { Err(Invalid(message)) }
}

impl PaperSize {
    /// The size as a sheet's label writes it: `A3`, `Letter`, `ANSI B`, `Arch E1`, `A3×4`.
    pub fn label(self) -> &'static str {
        use PaperSize::*;
        match self {
            A0 => "A0",
            A1 => "A1",
            A2 => "A2",
            A3 => "A3",
            A4 => "A4",
            A5 => "A5",
            Letter => "Letter",
            Legal => "Legal",
            AnsiA => "ANSI A",
            AnsiB => "ANSI B",
            AnsiC => "ANSI C",
            AnsiD => "ANSI D",
            AnsiE => "ANSI E",
            AnsiF => "ANSI F",
            ArchA => "Arch A",
            ArchB => "Arch B",
            ArchC => "Arch C",
            ArchD => "Arch D",
            ArchE => "Arch E",
            ArchE1 => "Arch E1",
            A0x2 => "A0×2",
            A0x3 => "A0×3",
            A1x3 => "A1×3",
            A1x4 => "A1×4",
            A2x3 => "A2×3",
            A2x4 => "A2×4",
            A2x5 => "A2×5",
            A3x3 => "A3×3",
            A3x4 => "A3×4",
            A3x5 => "A3×5",
            A3x6 => "A3×6",
            A3x7 => "A3×7",
            A4x3 => "A4×3",
            A4x4 => "A4×4",
            A4x5 => "A4×5",
            A4x6 => "A4×6",
            A4x7 => "A4×7",
            A4x8 => "A4×8",
            A4x9 => "A4×9",
        }
    }
}

impl Sheet {
    /// The size's label: its standard name, or the two sides of a custom one, short side first
    /// (`210 x 297 mm`, to a tenth of a millimetre when it isn't whole).
    pub fn size_label(&self) -> String {
        match self.size {
            SheetSize::Standard(size) => size.label().to_string(),
            SheetSize::Custom { sides_mm: [a, b] } => {
                let side = |v: f64| {
                    let v = (v * 10.0).round() / 10.0;
                    if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.1}") }
                };
                format!("{} x {} mm", side(a.min(b)), side(a.max(b)))
            }
        }
    }

    pub fn standard(size: PaperSize, orientation: Orientation) -> Sheet {
        Sheet { size: SheetSize::Standard(size), orientation }
    }

    /// The sheet's width and height as it lies.
    pub fn size_mm(&self) -> Result<Vec2> {
        let (short, long) = match self.size {
            SheetSize::Standard(size) => size.sides_mm(),
            SheetSize::Custom { sides_mm: [a, b] } => {
                for side in [a, b] {
                    require(side.is_finite() && side > 0.0 && side <= MAX_SIDE_MM, "a custom side is finite, above 0 and at most 5000 mm")?;
                }
                (a.min(b), a.max(b))
            }
        };
        Ok(match self.orientation {
            Orientation::Landscape => Vec2::new(long, short),
            Orientation::Portrait => Vec2::new(short, long),
        })
    }
}

impl DrawingBorderProfile {
    /// The built-in drawing border, after ISO 5457, for a sheet of any size (the module's notes
    /// say how it follows the standard).
    pub fn iso() -> DrawingBorderProfile {
        DrawingBorderProfile {
            margins: Margins { left_mm: 10.0, right_mm: 10.0, top_mm: 10.0, bottom_mm: 10.0 },
            filing_margin: false,
            drawing_border_line_mm: 0.7,
            gost_2_104: false,
            grid: GridRule::FromCentre { field_mm: 50.0 },
            skip_i_and_o: true,
            label_sides: LabelSides::Iso,
            zone_labels: true,
            grid_border_mm: 5.0,
            zone_label_cap_mm: default_zone_label_cap_mm(),
            zone_label_min_cap_mm: default_zone_label_min_cap_mm(),
            centring_mark_mm: Some(0.0),
            centring_mark_start: CentringMarkStart::SheetEdge,
            trimming_mark_mm: None,
        }
    }

    /// The margins as laid out: `margins`, with the filing margin on the left when it's on.
    pub fn laid_out_margins(&self) -> Margins {
        let left_mm = if self.filing_margin { FILING_MARGIN_MM } else { self.margins.left_mm };
        Margins { left_mm, ..self.margins }
    }

    /// Checks what doesn't depend on the sheet: call it when a profile is read. [`Self::layout`]
    /// calls it too.
    pub fn validate(&self) -> Result<()> {
        // Every margin as given, the left one too while the filing margin stands in for it, so
        // turning the filing margin off never brings back a bad value.
        for margin in self.margins.sides() {
            require(margin.is_finite() && (0.0..=MAX_SIDE_MM).contains(&margin), "a margin is finite and 0 to 5000 mm")?;
        }
        require(
            self.zone_label_cap_mm.is_finite()
                && self.zone_label_cap_mm <= MAX_SIDE_MM
                && self.zone_label_min_cap_mm.is_finite()
                && (MIN_ZONE_CAP_MM..=self.zone_label_cap_mm).contains(&self.zone_label_min_cap_mm),
            "zone label heights are finite and 2 to 5000 mm, with the minimum no higher than the preferred height",
        )?;
        let line = self.drawing_border_line_mm;
        require(line.is_finite() && line > 0.0 && line <= MAX_LINE_MM, "the drawing border's line is above 0 and at most 10 mm wide")?;
        match self.grid {
            GridRule::None => {}
            GridRule::FromCentre { field_mm } => {
                require(field_mm.is_finite() && (MIN_FIELD_MM..=MAX_FIELD_MM).contains(&field_mm), "a field is 1 to 1000 mm long")?
            }
            GridRule::Equal { columns, rows } => {
                let counts = 1..=MAX_EQUAL_FIELDS;
                require(counts.contains(&columns) && counts.contains(&rows), "an equal division has 1 to 200 fields each way")?
            }
        }
        // The grid reference border lies in the margins, and the trimming marks between it and the
        // sheet border (ISO 5457 4.5), so the narrowest margin laid out bounds both.
        let narrowest = self.laid_out_margins().sides().into_iter().fold(f64::INFINITY, f64::min);
        let g = self.grid_border_mm;
        require(g.is_finite() && g >= 0.0 && g <= narrowest, "the grid reference border lies between the sheet border and the drawing border")?;
        // Its field marks run from the drawing border out to it, so closer than a field's shortest
        // length they would be slivers drawn on the drawing border's own line.
        require(g == 0.0 || g >= MIN_FIELD_MM, "the grid reference border lies on the drawing border or at least 1 mm outside it")?;
        if let Some(reach) = self.centring_mark_mm {
            let fits = reach.is_finite() && (0.0..=MAX_SIDE_MM).contains(&reach);
            require(fits, "a centring mark ends on the drawing border or at most 5000 mm inside it")?;
            // Else it would start and end on the drawing border.
            let outside = match self.centring_mark_start {
                CentringMarkStart::SheetEdge => narrowest,
                CentringMarkStart::GridBorder => g,
            };
            require(outside > 0.0 || reach > 0.0, "a centring mark needs room outside the drawing border to start from, or a reach inside it")?;
        }
        if let Some([length, width]) = self.trimming_mark_mm {
            let fits = length.is_finite() && length <= MAX_SIDE_MM && width > 0.0 && width <= length;
            require(fits, "a trimming mark is above 0, at most 5000 mm long and no wider than it is long")?;
            require(width <= narrowest - g, "a trimming mark lies between the sheet border and the grid reference border")?;
        }
        Ok(())
    }

    /// The drawing border and the marks around it on `sheet`.
    pub fn layout(&self, sheet: &Sheet) -> Result<SheetLayout> {
        self.validate()?;
        let size = sheet.size_mm()?;
        let m = self.laid_out_margins();
        let drawing_border = Aabb2 { min: Vec2::new(m.left_mm, m.bottom_mm), max: Vec2::new(size.x - m.right_mm, size.y - m.top_mm) };
        let space = drawing_border.size();
        require(space.x >= MIN_DRAWING_SPACE_MM && space.y >= MIN_DRAWING_SPACE_MM, "the margins leave no drawing space")?;
        // A sheet too small or with too narrow a left margin keeps the plain frame rather than
        // refusing to lay out a drawing that was valid before the columns existed.
        let gost_2_104 = self.gost_2_104 && m.left_mm >= GOST_COLUMNS_MM && space.y >= GOST_FRAME_GROUP_MM;
        let (across, down) = match self.grid {
            GridRule::None => (vec![], vec![]),
            GridRule::FromCentre { field_mm } => (
                from_centre(drawing_border.min.x, drawing_border.max.x, size.x / 2.0, field_mm)?,
                from_centre(drawing_border.min.y, drawing_border.max.y, size.y / 2.0, field_mm)?,
            ),
            GridRule::Equal { columns, rows } => {
                (equal(drawing_border.min.x, drawing_border.max.x, columns), equal(drawing_border.min.y, drawing_border.max.y, rows))
            }
        };
        let columns = fields(&across, |i| (i + 1).to_string());
        // Rows run top to bottom: the edges are in rising y, so the top row comes last.
        let mut rows = fields(&down, |_| String::new());
        rows.reverse();
        for (i, row) in rows.iter_mut().enumerate() {
            row.label = letters(i, self.skip_i_and_o);
        }
        let sheet_border = Aabb2 { min: Vec2::ZERO, max: size };
        let grid_border = drawing_border.inflated(self.grid_border_mm);
        let start = match self.centring_mark_start {
            CentringMarkStart::SheetEdge => sheet_border,
            CentringMarkStart::GridBorder => grid_border,
        };
        let centring_marks = match self.centring_mark_mm {
            Some(reach) => centring_marks(start, drawing_border, size, reach)?,
            None => Vec::new(),
        };
        let trimming_marks = match self.trimming_mark_mm {
            Some(mark) => trimming_marks(size, mark)?,
            None => Vec::new(),
        };
        Ok(SheetLayout {
            sheet_border,
            drawing_border,
            drawing_border_line_mm: self.drawing_border_line_mm,
            columns,
            rows,
            label_sides: self.label_sides.on(sheet),
            zone_labels: self.zone_labels,
            gost_2_104,
            size_label: sheet.size_label(),
            zone_label_cap_mm: self.zone_label_cap_mm,
            zone_label_min_cap_mm: self.zone_label_min_cap_mm,
            grid_border,
            centring_marks,
            trimming_marks,
        })
    }
}

/// ISO 5457's grid line width (the drawings study, section 11.3): the grid reference border and the
/// marks at its field edges.
pub const GRID_LINE_MM: f64 = 0.35;

/// Where a frame label's text sits, along its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelAlign {
    /// `at` is the middle of the text.
    Centre,
    /// `at` is the start of the text.
    Left,
    /// `at` is the end of the text.
    Right,
}

/// One text the frame prints: a zone's letter or number, or the sheet's size.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameLabel {
    pub text: String,
    /// The built-in message whose word replaces `text` when the drawing is laid out, for the
    /// GOST captions whose Russian `text` is their fallback. None for a typed label.
    pub message: Option<&'static str>,
    /// The longest the laid-out text may run along its baseline, in sheet millimetres, leaving
    /// clearance inside its caption cell. None for a typed label that is not fitted to a cell.
    pub room_mm: Option<f64>,
    /// In sheet millimetres: the middle of the text's capital height, and its middle or its start
    /// along the line ([`LabelAlign`]).
    pub at: Vec2,
    pub cap_mm: f64,
    pub align: LabelAlign,
    /// How the baseline is turned, anticlockwise in radians about its cap-height centre.
    pub angle: f64,
}

/// One value a GOST 2.104 frame fills in: the sheet designation repeated upside down inside the
/// frame at its upper left, and the value columns beside the additional captions on its left.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameField {
    /// The name typed text over it is kept under in the sheet's overrides. The duplicate
    /// designation shares `identification_number` with the title block's designation cell.
    pub name: &'static str,
    /// The caption the field belongs to, for the editor that fills it in.
    pub caption: &'static str,
    /// The whole field, in sheet millimetres.
    pub rect: Aabb2,
    pub cap_mm: f64,
    pub angle: f64,
    /// The field's extent along the baseline, in millimetres: its long side.
    pub along_mm: f64,
    /// The field's extent across the baseline, in millimetres: its narrow side.
    pub across_mm: f64,
}

/// The cap height of a zone label (ISO 5457: at least 3.5 mm), or as high as the strip between the
/// drawing border and the grid reference border leaves, with a clearance each side.
const fn default_zone_label_cap_mm() -> f64 {
    3.5
}

fn is_default_zone_label_cap_mm(value: &f64) -> bool {
    *value == default_zone_label_cap_mm()
}

const fn default_zone_label_min_cap_mm() -> f64 {
    MIN_ZONE_CAP_MM
}

fn is_default_zone_label_min_cap_mm(value: &f64) -> bool {
    *value == default_zone_label_min_cap_mm()
}

/// The least cap height a zone label has (ISO 3098's smallest lettering is 2.5; the strip a thin
/// border leaves is no less than this plus its clearances).
const MIN_ZONE_CAP_MM: f64 = 2.0;
/// The cap height of the sheet size's label.
const SIZE_CAP_MM: f64 = 2.5;
/// The room kept between a label's capitals and the line beside them.
const CLEAR_MM: f64 = 0.4;
/// The most labels a frame prints: a profile cut into more zones than any drawing needs is left
/// unlabelled, so it never fills a sheet with text.
pub const MAX_FRAME_LABELS: usize = 200;

impl SheetLayout {
    /// The fields of GOST 2.104's frame, in sheet millimetres: the duplicate designation at the
    /// upper left inside the drawing border, turned half a turn, then the seven value cells of the
    /// additional columns, read up the sheet like their captions.
    pub fn frame_fields(&self) -> Vec<FrameField> {
        let mut out = Vec::new();
        if !self.gost_2_104 {
            return out;
        }
        let d = self.drawing_border;
        if let Some(rect) = cad_geom::drawing_frame::upper_left_cell(d, GOST_DUPLICATE_WIDTH_MM, GOST_DUPLICATE_HEIGHT_MM) {
            out.push(FrameField {
                name: "identification_number",
                caption: "Обозначение документа",
                rect,
                cap_mm: GOST_DUPLICATE_CAP_MM,
                angle: std::f64::consts::PI,
                along_mm: GOST_DUPLICATE_WIDTH_MM,
                across_mm: GOST_DUPLICATE_HEIGHT_MM,
            });
        }
        let columns = gost_columns(d);
        for (rect, (caption, name, height)) in columns.top.iter().map(|column| column.value).zip(GOST_TOP_CELLS) {
            out.push(FrameField {
                name,
                caption,
                rect,
                cap_mm: GOST_COLUMN_CAP_MM,
                angle: std::f64::consts::FRAC_PI_2,
                along_mm: height,
                across_mm: GOST_VALUE_COLUMN_MM,
            });
        }
        for (rect, (caption, name, height)) in columns.bottom.iter().map(|column| column.value).zip(GOST_BOTTOM_CELLS) {
            out.push(FrameField {
                name,
                caption,
                rect,
                cap_mm: GOST_COLUMN_CAP_MM,
                angle: std::f64::consts::FRAC_PI_2,
                along_mm: height,
                across_mm: GOST_VALUE_COLUMN_MM,
            });
        }
        out
    }

    /// The texts the frame prints: ISO's zone labels and size when its profile asks
    /// ([`DrawingBorderProfile::zone_labels`]), and GOST 2.104's additional-column captions and
    /// format label when that profile asks. ISO's marks are:
    /// each column's number on the top and bottom, each row's letter on the left and right, on the
    /// sides the profile labels, centred in the strip between the drawing border and the grid
    /// reference border; and the sheet's size in the margin outside the grid reference border at
    /// the bottom left. The strip is what the two lines' half widths leave between the borders. A text
    /// its strip has no room for, a zone shorter than its label is tall, and all the zones' labels when
    /// the sides labelled would carry more than [`MAX_FRAME_LABELS`], are left out.
    pub fn frame_labels(&self) -> Vec<FrameLabel> {
        let mut out = Vec::new();
        if self.gost_2_104 {
            self.gost_frame_labels(&mut out);
        }
        if !self.zone_labels {
            return out;
        }
        let (d, g) = (self.drawing_border, self.grid_border);
        // Each line is centred on its edge, so half of it reaches into the strip: the drawing border's
        // on the inside, the grid reference border's on the outside. The text lies in what remains.
        let (inner, outer) = (self.drawing_border_line_mm / 2.0, GRID_LINE_MM / 2.0);
        let strip = (d.min.x - g.min.x).min(d.min.y - g.min.y).min(g.max.x - d.max.x).min(g.max.y - d.max.y) - inner - outer;
        let cap_mm = self.zone_label_cap_mm.min(strip - 2.0 * CLEAR_MM);
        let side = self.label_sides;
        // The labels there would be on the sides labelled, before any is left out for its zone's length.
        let count = self.columns.len() * (usize::from(side.top) + usize::from(side.bottom))
            + self.rows.len() * (usize::from(side.left) + usize::from(side.right));
        if cap_mm >= self.zone_label_min_cap_mm && count <= MAX_FRAME_LABELS {
            let mid = |a: f64, b: f64| (a + b) / 2.0;
            let mut put = |text: &str, at: Vec2| {
                out.push(FrameLabel { text: text.to_string(), message: None, room_mm: None, at, cap_mm, align: LabelAlign::Centre, angle: 0.0 });
            };
            for column in self.columns.iter().filter(|f| f.to_mm - f.from_mm >= cap_mm * 1.2) {
                let x = mid(column.from_mm, column.to_mm);
                if side.top {
                    put(&column.label, Vec2::new(x, mid(d.max.y + inner, g.max.y - outer)));
                }
                if side.bottom {
                    put(&column.label, Vec2::new(x, mid(g.min.y + outer, d.min.y - inner)));
                }
            }
            for row in self.rows.iter().filter(|f| f.to_mm - f.from_mm >= cap_mm * 1.2) {
                let y = mid(row.from_mm, row.to_mm);
                if side.left {
                    put(&row.label, Vec2::new(mid(g.min.x + outer, d.min.x - inner), y));
                }
                if side.right {
                    put(&row.label, Vec2::new(mid(d.max.x + inner, g.max.x - outer), y));
                }
            }
        }
        // Below the grid reference border (or the drawing border's own line when there is none), near
        // the drawing border's left edge.
        let edge = if g.min.y < d.min.y { outer } else { inner };
        let room = g.min.y - edge;
        if room >= SIZE_CAP_MM + 2.0 * CLEAR_MM && !self.size_label.is_empty() {
            let at = Vec2::new(d.min.x + 2.0, room / 2.0);
            out.push(FrameLabel {
                text: self.size_label.clone(),
                message: None,
                room_mm: None,
                at,
                cap_mm: SIZE_CAP_MM,
                align: LabelAlign::Left,
                angle: 0.0,
            });
        }
        out
    }

    /// GOST 2.104's captions in the 5 mm column left of the frame, turned to read up the sheet, and
    /// the sheet's format under the frame near its right side.
    fn gost_frame_labels(&self, out: &mut Vec<FrameLabel>) {
        for (cell, text) in gost_label_cells(self.drawing_border) {
            out.push(FrameLabel {
                text: text.to_string(),
                message: gost_label_message(text),
                room_mm: Some(cad_geom::drawing_frame::cleared_length(cell.min.y, cell.max.y, CLEAR_MM)),
                at: cell.center(),
                cap_mm: GOST_COLUMN_CAP_MM,
                align: LabelAlign::Centre,
                angle: std::f64::consts::FRAC_PI_2,
            });
        }
        let d = self.drawing_border;
        let room = d.min.y - self.drawing_border_line_mm / 2.0;
        if !self.size_label.is_empty() && room >= GOST_COLUMN_CAP_MM + 2.0 * CLEAR_MM {
            out.push(FrameLabel {
                text: format!("Формат {}", self.size_label),
                message: Some("drawing.paper.frame.format"),
                room_mm: None,
                at: Vec2::new(d.max.x - GOST_FORMAT_INSET_MM, room / 2.0),
                cap_mm: GOST_COLUMN_CAP_MM,
                align: LabelAlign::Right,
                angle: 0.0,
            });
        }
    }

    /// What the drawing border draws, as paper groups of kind `drawing_border` for `object`, in this
    /// order and each left out when it has nothing: the drawing border, closed,
    /// `drawing_border_line_mm` wide; the grid reference border and a mark at each edge between two
    /// fields, from the drawing border out to it on every side, [`GRID_LINE_MM`] wide; the centring
    /// marks in the drawing border's width; the trimming marks, filled. The grid's labels are text,
    /// which the paper scene doesn't have yet.
    pub fn paper(&self, object: u64) -> Vec<Group> {
        let line = |a, b, width_mm| Item::Stroke { path: vec![Seg2::Line { a, b }], closed: false, width_mm, pattern: None };
        let outline = |r, width_mm| Item::Stroke { path: rectangle(r).segs, closed: true, width_mm, pattern: None };
        let (d, g) = (self.drawing_border, self.grid_border);
        let mut grid = Vec::new();
        // No fields, or a grid reference border on the drawing border: no grid to draw.
        if !self.columns.is_empty() && g.min.x < d.min.x {
            grid.push(outline(g, GRID_LINE_MM));
            // Each field's far edge but the last's: left to right, and top to bottom.
            for x in self.columns.iter().take(self.columns.len().saturating_sub(1)).map(|f| f.to_mm) {
                grid.push(line(Vec2::new(x, g.min.y), Vec2::new(x, d.min.y), GRID_LINE_MM));
                grid.push(line(Vec2::new(x, d.max.y), Vec2::new(x, g.max.y), GRID_LINE_MM));
            }
            for y in self.rows.iter().take(self.rows.len().saturating_sub(1)).map(|f| f.from_mm) {
                grid.push(line(Vec2::new(g.min.x, y), Vec2::new(d.min.x, y), GRID_LINE_MM));
                grid.push(line(Vec2::new(d.max.x, y), Vec2::new(g.max.x, y), GRID_LINE_MM));
            }
        }
        if self.gost_2_104 {
            let columns = gost_columns(d);
            let corner = cad_geom::drawing_frame::upper_left_cell(d, GOST_DUPLICATE_WIDTH_MM, GOST_DUPLICATE_HEIGHT_MM);
            let rules = cad_geom::drawing_frame::edge_rules(d, &columns, corner);
            for r in rules.outlines {
                grid.push(outline(r, self.drawing_border_line_mm));
            }
            let cell_line = self.drawing_border_line_mm / 2.0;
            for [a, b] in rules.dividers {
                grid.push(line(a, b, cell_line));
            }
            for [a, b] in rules.border_dividers {
                grid.push(line(a, b, self.drawing_border_line_mm));
            }
        }
        let centring = self.centring_marks.iter().map(|&[a, b]| line(a, b, self.drawing_border_line_mm)).collect();
        let trimming = self.trimming_marks.iter().map(|&r| Item::Fill { region: Region2 { outer: rectangle(r), holes: vec![] } }).collect();
        [vec![outline(d, self.drawing_border_line_mm)], grid, centring, trimming]
            .into_iter()
            .filter(|items| !items.is_empty())
            .map(|items| Group { object, kind: ObjectKind::DrawingBorder, items })
            .collect()
    }
}

/// GOST 2.104's additional columns, left to right: a 5 mm caption column and a 7 mm column for the
/// entries, immediately left of the drawing border.
const GOST_COLUMNS_MM: f64 = 12.0;
const GOST_CAPTION_COLUMN_MM: f64 = 5.0;
const GOST_VALUE_COLUMN_MM: f64 = 7.0;
/// The caption height and the height both column groups need beside the drawing border.
const GOST_COLUMN_CAP_MM: f64 = 2.5;
const GOST_FRAME_GROUP_MM: f64 = 265.0;
/// Where the format label's right end sits inside the drawing border's right edge.
const GOST_FORMAT_INSET_MM: f64 = 15.0;
/// The duplicate designation's field at the upper left inside the drawing border: 70 mm by 14 mm,
/// its designation set at the title block's designation height but turned upside down.
const GOST_DUPLICATE_WIDTH_MM: f64 = 70.0;
const GOST_DUPLICATE_HEIGHT_MM: f64 = 14.0;
const GOST_DUPLICATE_CAP_MM: f64 = 5.0;
/// From the top of the drawing border down: the two cells of the upper group, each with its caption,
/// value key and height.
const GOST_TOP_CELLS: [(&str, &str, f64); 2] = [("Перв. примен.", "frame_first_used", 60.0), ("Справ. №", "frame_reference_number", 60.0)];
/// From the bottom of the drawing border up: the five cells of the lower group.
const GOST_BOTTOM_CELLS: [(&str, &str, f64); 5] = [
    ("Инв. № подл.", "frame_original_inventory_number", 25.0),
    ("Подп. и дата", "frame_original_signature_date", 35.0),
    ("Взам. инв. №", "frame_replacement_inventory_number", 25.0),
    ("Инв. № дубл.", "frame_duplicate_inventory_number", 25.0),
    ("Подп. и дата", "frame_release_signature_date", 35.0),
];

/// Whether `name` is one of the seven value fields in GOST 2.104's additional columns (not the
/// duplicate designation, which is the title block's own `identification_number`).
pub fn is_gost_frame_field(name: &str) -> bool {
    GOST_TOP_CELLS.iter().chain(GOST_BOTTOM_CELLS.iter()).any(|(_, key, _)| *key == name)
}

/// The names of the seven value fields in GOST 2.104's additional columns.
pub fn gost_frame_field_names() -> impl Iterator<Item = &'static str> {
    GOST_TOP_CELLS.iter().chain(GOST_BOTTOM_CELLS.iter()).map(|(_, key, _)| *key)
}

/// The value and caption cells of GOST 2.104's additional columns, laid out beside `d`.
fn gost_columns(d: Aabb2) -> cad_geom::drawing_frame::EdgeColumns {
    let top = GOST_TOP_CELLS.map(|(_, _, height)| height);
    let bottom = GOST_BOTTOM_CELLS.map(|(_, _, height)| height);
    cad_geom::drawing_frame::edge_columns(d, GOST_CAPTION_COLUMN_MM, GOST_VALUE_COLUMN_MM, &top, &bottom)
}

/// The caption cells of GOST 2.104's additional columns, their rectangles in sheet millimetres:
/// the upper group from the top down, then the lower group from the bottom up.
fn gost_label_cells(d: Aabb2) -> Vec<(Aabb2, &'static str)> {
    let columns = gost_columns(d);
    columns
        .top
        .iter()
        .map(|column| column.caption)
        .zip(GOST_TOP_CELLS.map(|(text, _, _)| text))
        .chain(columns.bottom.iter().map(|column| column.caption).zip(GOST_BOTTOM_CELLS.map(|(text, _, _)| text)))
        .collect()
}

/// The built-in message of one of GOST 2.104's additional-column captions, whose Russian text
/// in [`GOST_TOP_CELLS`] and [`GOST_BOTTOM_CELLS`] is its fallback.
fn gost_label_message(caption: &str) -> Option<&'static str> {
    Some(match caption {
        "Перв. примен." => "drawing.paper.frame.first_used",
        "Справ. №" => "drawing.paper.frame.reference_number",
        "Инв. № подл." => "drawing.paper.frame.original_inventory",
        "Подп. и дата" => "drawing.paper.frame.signature_date",
        "Взам. инв. №" => "drawing.paper.frame.replacement_inventory",
        "Инв. № дубл." => "drawing.paper.frame.duplicate_inventory",
        _ => return None,
    })
}

/// `r`'s outline, anticlockwise from its lower-left corner.
fn rectangle(r: Aabb2) -> Loop2 {
    Loop2::polygon(&[r.min, Vec2::new(r.max.x, r.min.y), r.max, Vec2::new(r.min.x, r.max.y)])
}

/// The four centring marks: on the sheet's centre lines, from the edges of `start` to `reach`
/// inside the drawing border, which must not take them past the centre.
fn centring_marks(start: Aabb2, drawing_border: Aabb2, size: Vec2, reach: f64) -> Result<Vec<[Vec2; 2]>> {
    let (cx, cy) = (size.x / 2.0, size.y / 2.0);
    let (lo, hi) = (drawing_border.min, drawing_border.max);
    let room = (cx - lo.x).min(hi.x - cx).min(cy - lo.y).min(hi.y - cy);
    require(reach <= room, "a centring mark stops at the sheet's centre lines")?;
    Ok(vec![
        [Vec2::new(cx, start.min.y), Vec2::new(cx, lo.y + reach)],
        [Vec2::new(cx, start.max.y), Vec2::new(cx, hi.y - reach)],
        [Vec2::new(start.min.x, cy), Vec2::new(lo.x + reach, cy)],
        [Vec2::new(start.max.x, cy), Vec2::new(hi.x - reach, cy)],
    ])
}

/// The trimming marks: at each corner of the sheet, a rectangle `length` along each edge and
/// `width` into the sheet, the two overlapping in the corner.
fn trimming_marks(size: Vec2, [length, width]: [f64; 2]) -> Result<Vec<Aabb2>> {
    // Any longer and the two marks on one edge would meet.
    require(length <= size.x.min(size.y) / 2.0, "a trimming mark is at most half the sheet's shorter side long")?;
    // The span `extent` long from one end of `0..side`, the far end when `far`.
    let span = |far: bool, side: f64, extent: f64| if far { (side - extent, side) } else { (0.0, extent) };
    let mut marks = Vec::with_capacity(8);
    for (right, top) in [(false, false), (true, false), (false, true), (true, true)] {
        for (across, up) in [(length, width), (width, length)] {
            let ((x0, x1), (y0, y1)) = (span(right, size.x, across), span(top, size.y, up));
            marks.push(Aabb2 { min: Vec2::new(x0, y0), max: Vec2::new(x1, y1) });
        }
    }
    Ok(marks)
}

/// The field edges from `lo` to `hi`, in rising order, for fields of `field` out from `centre`.
fn from_centre(lo: f64, hi: f64, centre: f64, field: f64) -> Result<Vec<f64>> {
    let (below, above) = (centre - lo, hi - centre);
    require(below > SLIVER_MM && above > SLIVER_MM, "the sheet's centre lines cross the drawing border")?;
    // At most MAX_SIDE_MM / MIN_FIELD_MM per half: a bounded count.
    let n = (below.max(above) / field).round().max(1.0);
    let count = |half: f64| n.min(((half - SLIVER_MM) / field).ceil()) as usize;
    let (k_below, k_above) = (count(below), count(above));
    let mut edges = Vec::with_capacity(k_below + k_above + 1);
    edges.push(lo);
    edges.extend((1..k_below).rev().map(|j| centre - j as f64 * field));
    edges.push(centre);
    edges.extend((1..k_above).map(|j| centre + j as f64 * field));
    edges.push(hi);
    Ok(edges)
}

/// The edges of `n` equal fields from `lo` to `hi`, ending exactly at `hi`.
fn equal(lo: f64, hi: f64, n: u32) -> Vec<f64> {
    let step = (hi - lo) / f64::from(n);
    (0..n).map(|i| lo + f64::from(i) * step).chain(std::iter::once(hi)).collect()
}

fn fields(edges: &[f64], label: impl Fn(usize) -> String) -> Vec<Field> {
    edges
        .windows(2)
        .enumerate()
        .filter_map(|(i, w)| match *w {
            [from_mm, to_mm] => Some(Field { from_mm, to_mm, label: label(i) }),
            _ => None,
        })
        .collect()
}

/// The letters a drawing's views are named by (#13044): views placed apart from their projection
/// place, and section and auxiliary views, draw them from this one sequence. I, O and Q are skipped
/// (they read as 1, 0 and O), as detail views' labels skip them.
pub const VIEW_LETTERS: &[u8] = b"ABCDEFGHJKLMNPRSTUVWXYZ";

/// The `i`th view letter (0 is A): [`VIEW_LETTERS`], then AA, AB and on.
pub fn view_letter(i: usize) -> Option<String> {
    letters_from_alphabet(i, VIEW_LETTERS)
}

/// The row label for row `i` (0 is A): A to Z, then AA, AB and on (without I and O if asked).
pub fn letters(i: usize, skip_i_and_o: bool) -> String {
    const ALL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const NO_I_O: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    let alphabet = if skip_i_and_o { NO_I_O } else { ALL };
    letters_from_alphabet(i, alphabet).unwrap_or_default()
}

/// The same bijective sequence for a caller's alphabet (zones, details and section labels).
/// At least two letters keep the work logarithmic even for the largest index.
pub(crate) fn letters_from_alphabet(i: usize, alphabet: &[u8]) -> Option<String> {
    let base = alphabet.len();
    if base < 2 {
        return None;
    }
    let mut out = Vec::new();
    // Bijective numbering: after the last letter comes AA, not BA.
    let mut n = i.saturating_add(1);
    while n > 0 {
        n -= 1;
        out.push(char::from(*alphabet.get(n % base)?));
        n /= base;
    }
    Some(out.iter().rev().collect())
}

#[cfg(test)]
#[path = "drawing_sheet_tests.rs"]
mod tests;
