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

#[derive(Clone, Debug)]
pub struct FigureState {
    pub face: Face,
    pub blend_toes: bool,
    pub side: usize,
    pub both_sides: bool,
    pub partial: bool,
    pub root: usize,
    pub groove: usize,
    pub advanced: bool,
    pub tack_mode: usize,
    pub add_fillet: bool,
    pub by_leg: bool,
    pub spans: bool,
    pub span_values: [f64; 3],
    pub staggered: bool,
    pub values: std::collections::BTreeMap<&'static str, f64>,
    pub letters: std::collections::BTreeSet<&'static str>,
}

pub struct SizeRow<'a> {
    pub name: &'static str,
    pub value: &'a mut String,
    pub hint: Option<&'static str>,
}
pub struct SizeSection<'a> {
    pub figure: SizeFigure,
    pub geometry: FigureState,
    pub rows: Vec<SizeRow<'a>>,
    pub focus: &'a mut Option<&'static str>,
    pub selected: &'a mut Option<&'static str>,
}
