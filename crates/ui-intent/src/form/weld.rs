//! Weld geometry and independently editable dimension values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Face {
    /// No surface finish given (the default): the bead is drawn with its type's usual contour.
    #[default]
    Standard,
    Flat,
    Convex,
    Concave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeFigure {
    Fillet,
    Groove,
    Spot,
    Plug,
    Stud,
    Overlay,
    Edge,
    Seam,
    Tack,
}

/// What the size sketch draws: the weld as it is set now, and the sizes it dimensions.
#[derive(Clone, Debug)]
pub struct FigureState {
    pub face: Face,
    pub blend_toes: bool,
    /// 0: the arrow side, 1: the other side (the sketch is mirrored).
    pub side: usize,
    pub both_sides: bool,
    pub partial: bool,
    pub root: usize,
    /// The groove's shape, as an index into the document's groove names.
    pub groove: usize,
    pub tack_mode: usize,
    /// A surfacing layer laid as separate rows (else one smooth layer).
    pub rows: bool,
    /// How a smooth surfacing layer's edges are built: 0 square, 1 run out at 45°, 2 rounded.
    pub smooth_edges: usize,
    /// A butt weld on a touching mitre (B18): the corner's section is drawn, not two plates.
    pub mitre: bool,
    /// How far a stud's collar stands out and up on the sketch, by its process.
    pub stud_collar: [f32; 2],
    /// The sizes typed as plain numbers, by letter.
    pub values: std::collections::BTreeMap<&'static str, f64>,
    /// The sizes that have a box in the panel right now, by letter: only these are dimensioned.
    pub shown: std::collections::BTreeSet<&'static str>,
    /// The size whose box holds the keyboard: its dimension is drawn stronger.
    pub highlight: Option<&'static str>,
}

/// One labelled value box: what it is in words on the left, its box and its unit on the right.
pub struct SizeRow<'a> {
    /// The row's name, which `SizeSection::focus` asks for. Unique among the rows of one section.
    pub name: &'static str,
    /// What the value is, in words.
    pub label: &'a str,
    /// The size's letter as the sketch shows it: written after the label.
    pub letter: Option<&'static str>,
    pub value: &'a mut String,
    /// Shown in the empty box: the value used when nothing is typed.
    pub placeholder: &'a str,
    /// The unit after the box.
    pub unit: &'a str,
    pub hint: Option<&'static str>,
}

/// Labelled value rows whose boxes and units line up in one column, under the size sketch when
/// there is one.
pub struct SizeSection<'a> {
    pub sketch: Option<(SizeFigure, FigureState)>,
    pub rows: Vec<SizeRow<'a>>,
    /// The row to give the keyboard, by name (a click on a letter in the sketch asks for the row
    /// of that name).
    pub focus: &'a mut Option<&'static str>,
    /// Scroll the panel so that these rows are in view (asked for once, when their section is
    /// opened from elsewhere).
    pub reveal: bool,
}
