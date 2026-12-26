//! What a STEP file draws as annotations: lines and filled triangles that look like a tolerance
//! frame, a datum or a note (AP242 `DRAUGHTING_CALLOUT`, AP203 `ANNOTATION_OCCURRENCE`). A drawing
//! is a picture: it says what it is called, where it lies and what the file links it to, and
//! never a tolerance's value.

use super::model::{Frame, P3};

/// The drawn annotations of a file, in the order of their entity numbers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawings {
    /// Those that can be read.
    pub drawings: Vec<Drawing>,
    /// One line for each drawing left out, each view, link or plane that cannot be followed and
    /// each limit reached.
    pub not_read: Vec<String>,
}

/// One drawn annotation.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The entity number of its callout, or of the annotation itself where no callout holds it.
    pub item: u64,
    /// Its name in the file.
    pub name: String,
    /// The name of its geometric set, which writers give the kind ("flatness", "datum"). A hint,
    /// not data. Empty where the file gives none.
    pub kind: String,
    /// The saved views that show it, by name.
    pub views: Vec<String>,
    /// The annotation plane the file puts it on, `x` its reading direction, in mm in the part's
    /// axes; its lines may lie in front of or behind it. For one with a place only, the place.
    /// `None` where the file gives neither.
    pub plane: Option<Frame>,
    /// Its lines and triangles; `None` where the file gives a place for it and no drawing.
    pub drawn: Option<Drawn>,
    /// The faces it points to, exact or triangulated (entity numbers).
    pub faces: Vec<u64>,
    /// The requirements it draws that the same file also holds as data.
    pub data: Vec<DrawingData>,
}

/// The size of a drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    /// Points its lines and triangles run through, each point of the file once per item.
    pub points: usize,
    /// Lines through two or more points.
    pub lines: usize,
    /// Full circles and ellipses.
    pub circles: usize,
    /// Filled triangles.
    pub triangles: usize,
    /// The least coordinates of its box, mm in the part's axes.
    pub min: P3,
    /// The greatest coordinates of its box, mm in the part's axes.
    pub max: P3,
    /// Its width along the reading direction and its height square to it, mm, on its plane.
    pub size: Option<[f64; 2]>,
}

/// A requirement held as data: type, value and references.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawingData {
    /// Its entity number.
    pub item: u64,
    /// What it is.
    pub kind: DataKind,
}

/// What a requirement held as data is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataKind {
    /// A datum, a datum feature or a datum target.
    Datum,
    /// A size, a distance or an angle.
    Dimension,
    /// A geometric tolerance.
    Tolerance,
}

impl DataKind {
    /// Its name in a command's reply.
    pub fn name(self) -> &'static str {
        match self {
            DataKind::Datum => "datum",
            DataKind::Dimension => "dimension",
            DataKind::Tolerance => "tolerance",
        }
    }
}
