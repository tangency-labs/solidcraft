//! A cell grid as data: the parameters of a grid of cells over a sketch area, and the plan the
//! kernel returns (`solidcraft_feature_cell_grid`): the cells with their closed loops, the counts and the
//! open area. The field it is planned over is a list of [`Loop2`] (an outer loop is a field, a
//! loop inside it a keep-out, a loop inside that a field again). Plain data: the meaning of each
//! field, the lattice and the clipping are the kernel's.
use serde::{Deserialize, Serialize};

pub use cad_geom::cell_grade::{GradeCurve, GradeOrigin};
use cad_values::{Loop2, Vec2};

/// What a cell looks like. Every shape has its inscribed diameter `size`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellShape {
    /// Regular hexagons, flat-top at angle 0.
    Hexagon,
    /// Axis-aligned squares.
    Square,
    /// Equilateral triangles pointing up and down alternately.
    Triangle,
    /// Circles on a [`DotGrid`].
    Circle,
    /// Regular polygons with `sides` sides on a [`DotGrid`].
    Polygon,
    /// Irregular convex cells: the Voronoi cells of the hexagonal grid's centres, each moved by a
    /// pseudo-random offset from `seed`.
    Voronoi,
}

/// The grid of centres for circles and polygons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DotGrid {
    /// Rows of centres offset by half a pitch.
    Hexagonal,
    /// Centres on a square grid.
    Square,
}

/// What happens to a cell the field's edge crosses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clip {
    /// Only cells entirely inside the field.
    Whole,
    /// Edges move onto lattice lines; partial cells are cut along the cell's own chords.
    Snap,
    /// Cells are trimmed to the field as drawn.
    Free,
}

/// The grid's parameters, in the sketch's units (mm and radians).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellGridSpec {
    /// The cell's shape.
    pub shape: CellShape,
    /// Sides of a polygon cell.
    pub sides: u32,
    /// The grid of centres for circles and polygons.
    pub dot_grid: DotGrid,
    /// The cell's inscribed diameter.
    pub size: f64,
    /// The gap between neighbouring cells.
    pub web: f64,
    /// The grid's rotation about the anchor.
    pub angle: f64,
    /// A cell centre sits here: this pins the lattice's phase.
    pub anchor: Vec2,
    /// What happens to a cell the field's edge crosses.
    pub clip: Clip,
    /// The least clearance from a cell's outline to every edge of the field (0: it may touch one),
    /// with `Clip::Whole`.
    #[serde(default)]
    pub margin: f64,
    /// What happens to a cell a keep-out's edge crosses (`None`: the same as `clip`).
    #[serde(default)]
    pub keepout_clip: Option<Clip>,
    /// With `Clip::Snap`, how many lattice lines further in each straight field edge moves.
    #[serde(default)]
    pub snap_inset: u32,
    /// Which pseudo-random pattern a voronoi grid uses.
    #[serde(default)]
    pub seed: u32,
    /// How far a voronoi cell's centre moves, 0 to 1 (0: the hexagonal grid's centres, 1: moved
    /// as far as they can be). Omitted: 0.7, the kernel's and the command's default.
    #[serde(default = "default_irregularity")]
    pub irregularity: f64,
    /// Rounds each corner of a voronoi cell with this radius (0: sharp corners).
    #[serde(default)]
    pub corner_radius: f64,
    /// Blends the cells' size or web with their distance from an origin (`None`: every cell the
    /// same).
    #[serde(default)]
    pub grade: Option<CellGrade>,
}

/// A grade: each cell's size or web blended, by the distance of its lattice centre from
/// `from`, from the grid's own value (at the origin) to a far value (at `range` and beyond).
/// The lattice stays the grid's: it is laid out for the largest cell and the thinnest web, so
/// no wall comes out thinner than the web.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellGrade {
    /// Where distances are measured from, in the sketch plane.
    pub from: GradeOrigin,
    /// The distance at which a graded value reaches its far value (mm).
    pub range: f64,
    /// How the value moves between the two.
    pub curve: GradeCurve,
    /// The cell size at `range` and beyond (`None`: the size is not graded).
    #[serde(default)]
    pub size_far: Option<f64>,
    /// The web at `range` and beyond (`None`: the web is not graded).
    #[serde(default)]
    pub web_far: Option<f64>,
    /// Cells that come out smaller than this are left out (0: none are).
    #[serde(default)]
    pub size_min: f64,
}

impl Default for CellGridSpec {
    /// The grid a new cell grid starts from.
    fn default() -> Self {
        CellGridSpec {
            shape: CellShape::Hexagon,
            sides: 8,
            dot_grid: DotGrid::Hexagonal,
            size: 5.0,
            web: 1.2,
            angle: 0.0,
            anchor: Vec2::ZERO,
            clip: Clip::Snap,
            keepout_clip: None,
            snap_inset: 0,
            seed: 0,
            irregularity: 0.7,
            corner_radius: 0.0,
            margin: 0.0,
            grade: None,
        }
    }
}

/// The irregularity of a voronoi grid whose record leaves it out.
fn default_irregularity() -> f64 {
    0.7
}

/// How a cell's opening came about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellKind {
    /// The whole cell.
    Whole,
    /// A cell cut exactly along snapped edges.
    Exact,
    /// A cell next to an edge that could not snap, cut to the largest single-chord piece.
    Fallback,
    /// A cell trimmed to the field as drawn.
    Free,
}

/// One cell's opening.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridCell {
    /// Lattice index along the first axis: with the parameters, `(i, j)` names the cell.
    pub i: i64,
    /// Lattice index along the second axis.
    pub j: i64,
    /// How the opening came about.
    pub kind: CellKind,
    /// The lattice centre of the cell, in the sketch plane.
    pub center: Vec2,
    /// The opening's closed loops: outer loops counter-clockwise, holes clockwise.
    pub loops: Vec<Loop2>,
    /// The opening's area (mm²).
    pub area: f64,
    /// How far along its grade the cell is, 0 (at the origin) to 1 (at the range and beyond),
    /// eased by the grade's curve; 0 without a grade.
    #[serde(default)]
    pub grade_fraction: f64,
}

/// The cells to open, and what they add up to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CellGridPlan {
    /// The cells.
    pub cells: Vec<GridCell>,
    /// Cells opened whole.
    pub whole: usize,
    /// Cells opened partially, fallback cells included.
    pub partial: usize,
    /// Partial cells next to an edge that could not snap.
    pub fallback: usize,
    /// The total area of the openings (mm²).
    pub open_area: f64,
    /// Things worth telling the user.
    pub warnings: Vec<String>,
}

/// A sketched cell and its layout, in the sketch's units (mm and radians): one closed profile of
/// lines and arcs repeated on the lattice `a = (pitch_x, 0)`, `b = (stagger * pitch_x, pitch_y)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SketchCell {
    /// The cell's outline in the cell's own coordinates.
    pub profile: Loop2,
    /// The cell's origin in those coordinates (`None`: the outline's centroid).
    #[serde(default)]
    pub origin: Option<Vec2>,
    /// The distance along a row between cell origins.
    pub pitch_x: f64,
    /// The distance between rows.
    pub pitch_y: f64,
    /// How far each row is shifted along the row against the one before, as a fraction of
    /// `pitch_x` (0 to 1; 0.5 gives hexagonal and brick layouts).
    #[serde(default)]
    pub stagger: f64,
    /// The cell's turn about its own origin (radians).
    #[serde(default)]
    pub cell_angle: f64,
    /// Mirror the cells with `i + j` odd.
    #[serde(default)]
    pub flip: bool,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn an_omitted_irregularity_is_the_default_one_and_a_given_one_round_trips() {
        let spec = CellGridSpec {
            shape: CellShape::Voronoi,
            sides: 8,
            dot_grid: DotGrid::Hexagonal,
            size: 5.0,
            web: 1.2,
            angle: 0.0,
            anchor: Vec2::ZERO,
            clip: Clip::Snap,
            margin: 0.0,
            keepout_clip: None,
            snap_inset: 0,
            seed: 3,
            irregularity: 0.25,
            corner_radius: 0.0,
            grade: None,
        };
        let json = serde_json::to_string(&spec).unwrap();
        assert_eq!(serde_json::from_str::<CellGridSpec>(&json).unwrap(), spec);
        // A record without the field means what the kernel and the command default to.
        let mut value = serde_json::to_value(spec).unwrap();
        value.as_object_mut().unwrap().remove("irregularity");
        let read: CellGridSpec = serde_json::from_value(value).unwrap();
        assert_eq!(read.irregularity, 0.7);
        assert_eq!(read, CellGridSpec { irregularity: 0.7, ..spec });
    }
}
