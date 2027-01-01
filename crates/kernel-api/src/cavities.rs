//! The hollows of a body and how wide the widest way out of each is, as the kernels answer
//! `Body::cavities`: for the check whether powder can leave a printed part.

use solidcore_record::Vec3;

/// What a hollow's way out is against the width asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CavityVerdict {
    /// The body closes the hollow all round.
    Sealed,
    /// It opens, but no way out is as wide as asked.
    TooNarrow,
    /// A ball as wide as asked gets out.
    WideEnough,
    /// The search could not tell.
    Unknown,
}

/// Where the widest way out of a hollow is narrowest.
#[derive(Clone, Debug, PartialEq)]
pub struct CavityOpening {
    /// The middle of the largest ball that passes there.
    pub at: Vec3,
    /// The way there, unit length, towards the outside.
    pub along: Vec3,
    /// That ball's diameter.
    pub width: f64,
    /// A ball this wide gets out: proved.
    pub at_least: f64,
    /// The ball's circle across the way, for drawing; its first point again at the end.
    pub rim: Vec<Vec3>,
}

/// A hollow of a body.
#[derive(Clone, Debug, PartialEq)]
pub struct Cavity {
    /// Its way out against the width asked for.
    pub verdict: CavityVerdict,
    /// The middle and the diameter of the largest ball found with room in it.
    pub ball: Option<(Vec3, f64)>,
    /// Three circles of that ball, square to each other, for drawing.
    pub outline: Vec<Vec<Vec3>>,
    /// `None` for a sealed one, and where no way was found.
    pub opening: Option<CavityOpening>,
    /// No ball wider than this gets out: proved. `None` where that is not known.
    pub at_most: Option<f64>,
    /// The faces round a sealed one.
    pub faces: Vec<usize>,
}

/// The hollows of a body.
#[derive(Clone, Debug, PartialEq)]
pub struct Cavities {
    /// The sealed ones first, then the open ones from the largest ball down.
    pub list: Vec<Cavity>,
    /// Hollows without room for a ball of this diameter are not looked for, sealed ones aside.
    pub smallest: f64,
    /// Whether the search came to its end: else a hollow may be missing.
    pub complete: bool,
}
