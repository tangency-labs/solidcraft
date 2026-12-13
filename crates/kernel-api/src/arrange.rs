//! Parts laid out on sheets ([`Arrange`]): outlines packed on a sheet clear of its holes and of
//! what is already on it, the footprints of bodies seen from above, the flat sides a body can be
//! laid on, and the turns that lay it there. Values only, so a build without a kernel names them
//! too; which parts, sheets, spacings and turns a layout is asked for is the application's.

use std::borrow::Cow;

use cad_values::{Vec2, Vec3};
use solidcore_record::brep::Brep;

use crate::Backend;

/// Most copies of one part a layout places.
pub const MAX_COPIES: usize = 10_000;
/// Most corners of one outline.
pub const MAX_CORNERS: usize = 4_096;
/// Most turns a part may be tried at.
pub const MAX_ROTATIONS: usize = 360;
/// Most improvement passes a layout makes.
pub const MAX_IMPROVE: usize = 10_000;
/// Most shapes already on a sheet a layout keeps clear of.
pub const MAX_OBSTACLES: usize = 2_000;
/// The corner budget a part's outline is coarsened to before a layout ([`Arrange::coarsen`]).
pub const COARSEN_BUDGET: f64 = 1e-3;

/// No turn: X, Y and Z where they are.
pub const IDENTITY: [Vec3; 3] = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];

/// A region: an outer ring and holes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape2 {
    /// The outer ring.
    pub outer: Vec<Vec2>,
    /// The holes.
    pub holes: Vec<Vec<Vec2>>,
}

/// A part to place.
#[derive(Clone, Debug, PartialEq)]
pub struct ArrangeItem {
    /// Its outline.
    pub shape: Shape2,
    /// How many copies.
    pub quantity: usize,
    /// The turns it may take, degrees.
    pub rotations_deg: Vec<f64>,
}

/// How parts are fitted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArrangeMethod {
    /// Each part's own outline, so one can tuck into another's corner.
    #[default]
    TrueShape,
    /// Each part's box, in neat rows.
    Rectangular,
}

/// How a layout is made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArrangeOptions {
    /// How parts are fitted.
    pub method: ArrangeMethod,
    /// The gap kept between parts, mm.
    pub spacing: f64,
    /// The gap kept from the sheet's edges and holes, mm.
    pub margin: f64,
    /// Whether a part may sit in another's hole.
    pub part_in_part: bool,
    /// Improvement passes after the first layout (0 to [`MAX_IMPROVE`]).
    pub improve: usize,
    /// The seed of the passes' choices: the same input and seed give the same layout.
    pub seed: u64,
}

impl Default for ArrangeOptions {
    fn default() -> Self {
        ArrangeOptions { method: ArrangeMethod::TrueShape, spacing: 0.0, margin: 0.0, part_in_part: true, improve: 0, seed: 1 }
    }
}

/// How far behind its time budget a layout is, as its caller judges it: what is given up to keep
/// up. Each step also does what the ones before it do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hurry {
    /// The full search.
    #[default]
    No,
    /// The first spot that fits wins.
    Quick,
    /// Each part still to place goes by its box at its turn.
    Boxes,
    /// No more parts are placed: those left count as unplaced.
    Stop,
}

/// Where one copy went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement2 {
    /// The part.
    pub item: usize,
    /// Which of its copies.
    pub copy: usize,
    /// Its turn, radians.
    pub angle: f64,
    /// Its move after the turn.
    pub shift: Vec2,
}

/// A box in the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds2 {
    /// Its low corner.
    pub min: Vec2,
    /// Its high corner.
    pub max: Vec2,
}

/// A layout ([`Arrange::arrange_hurried`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ArrangeResult {
    /// The copies placed.
    pub placed: Vec<Placement2>,
    /// The parts with copies left over.
    pub unplaced: Vec<usize>,
    /// The box round what was placed.
    pub used: Bounds2,
    /// How much of the sheet the parts cover.
    pub fill: f64,
    /// The most the caller's budget made the layout hurry.
    pub hurried: Hurry,
}

/// The outline a body covers seen from above.
#[derive(Clone, Debug, PartialEq)]
pub struct Footprint {
    /// The outline, counter-clockwise, in the XY coordinates of the turned body; no holes.
    pub shape: Shape2,
    /// How far the outline may be from the true one (mm).
    pub error: f64,
    /// Whether this is the convex hull of the body's drawing rather than its outline.
    pub hull: bool,
}

/// A plane the body has planar faces in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatSide {
    /// Out of the material, unit length.
    pub normal: Vec3,
    /// `normal · p` for a point `p` of the plane.
    pub offset: f64,
    /// The area of the body's faces in the plane, mm².
    pub area: f64,
    /// The direction of the longest straight edge of those faces, unit length, if they have one.
    pub edge: Option<Vec3>,
}

/// A planar face flattened in its own frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatFace {
    /// The outer ring and holes, in `(e1 · p, e2 · p)`.
    pub shape: Shape2,
    /// The first axis along the face, unit length.
    pub e1: Vec3,
    /// The second axis along the face, unit length.
    pub e2: Vec3,
    /// Out of the material, unit length.
    pub normal: Vec3,
    /// `normal · p` for a point `p` of the face.
    pub height: f64,
    /// How far the flattened rings may stray from the true boundary, mm.
    pub error: f64,
}

/// Why a layout or a footprint was not made, in the kernel's words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ArrangeError {
    /// The input was refused: a shape, an option, a body the kernel cannot outline.
    #[error("{0}")]
    Refused(Cow<'static, str>),
    /// The caller cancelled.
    #[error("{0}")]
    Cancelled(Cow<'static, str>),
}

/// A kernel's 2D layout ([`crate::OpKind::Arrange`]).
pub trait Arrange: Backend {
    /// A body made ready for its footprints: the costly part, done once however it is turned.
    type Shadow: Send + Sync;

    /// `items` laid out on `sheet` clear of `obstacles`, polling `cancel` and asking `hurry`
    /// how far behind its time budget it is.
    ///
    /// # Errors
    /// [`ArrangeError`]: a shape or option refused, or cancelled.
    fn arrange_hurried(
        &self,
        items: &[ArrangeItem],
        sheet: &Shape2,
        obstacles: &[Shape2],
        options: &ArrangeOptions,
        cancel: &dyn Fn() -> bool,
        hurry: &dyn Fn() -> Hurry,
    ) -> Result<ArrangeResult, ArrangeError>;

    /// Whether `a` and `b` are at least `clear` apart.
    fn apart(&self, a: &Shape2, b: &Shape2, clear: f64) -> bool;

    /// The line `by` inside the ring (outside it, for a `hole`), or `None` when nothing is left.
    fn margin_line(&self, ring: &[Vec2], by: f64, hole: bool) -> Option<Vec<Vec2>>;

    /// `shape` with corners closer than `reach` merged, enclosing it, within `budget`.
    fn coarsen(&self, shape: &Shape2, reach: f64, budget: f64) -> Shape2;

    /// `body` made ready for its footprints.
    ///
    /// # Errors
    /// [`ArrangeError`]: a body the kernel cannot outline, or cancelled.
    fn ready_for_footprints(&self, body: &Brep, cancel: &(dyn Fn() -> bool + Sync)) -> Result<Self::Shadow, ArrangeError>;

    /// The footprint of `shadows` moved as one, each turned by `rotation` (its columns: where X,
    /// Y and Z go) about the one origin, seen along -Z.
    ///
    /// # Errors
    /// [`ArrangeError`]: a drawing too detailed or with nothing to outline, or cancelled.
    fn footprint_of(&self, shadows: &[&Self::Shadow], rotation: [Vec3; 3], cancel: &(dyn Fn() -> bool + Sync)) -> Result<Footprint, ArrangeError>;

    /// The planes `body` has planar faces in, largest first; none for geometry the kernel cannot
    /// read.
    fn flat_sides(&self, body: &Brep) -> Vec<FlatSide>;

    /// The plane of `body`'s planar faces through `at`, within `tol`.
    fn side_at(&self, body: &Brep, at: Vec3, tol: f64) -> Option<FlatSide>;

    /// The planar face of `body` through `at`, within `tol`, flattened in its own frame.
    fn flat_face_at(&self, body: &Brep, at: Vec3, tol: f64) -> Option<FlatFace>;

    /// The turn whose X and Y are `x` and `y` made square, or `None` when they are parallel.
    fn plane_frame(&self, x: Vec3, y: Vec3) -> Option<[Vec3; 3]>;

    /// `v` in the frame whose axes are `rows`.
    fn in_frame(&self, rows: [Vec3; 3], v: Vec3) -> Vec3;

    /// Whether `a` and `b` point the same way or opposite ways, within `tol`.
    fn parallel(&self, a: Vec3, b: Vec3, tol: f64) -> bool;

    /// `v` turned by `angle` radians about `axis`.
    fn turned_about(&self, axis: Vec3, angle: f64, v: Vec3) -> Vec3;

    /// The turn that points `n` straight down.
    fn pointing_down(&self, n: Vec3) -> [Vec3; 3];

    /// `rotation` turned further about Z so `edge` runs along X.
    fn squared_up(&self, rotation: [Vec3; 3], edge: Vec3) -> [Vec3; 3];

    /// `r` as a turn by an angle (radians) about an axis.
    fn axis_angle(&self, r: [Vec3; 3]) -> (Vec3, f64);

    /// `v` given in the frame `rows`, back in space: the inverse of [`Arrange::in_frame`].
    fn out_of_frame(&self, rows: [Vec3; 3], v: Vec3) -> Vec3;

    /// The turn `rotation` followed by a turn of `angle` radians about Z.
    fn spun_about_z(&self, rotation: [Vec3; 3], angle: f64) -> [Vec3; 3];

    /// The box from `lo` to `hi` turned by `r`, seen from above: the rectangle round its corners.
    fn turned_box(&self, lo: Vec3, hi: Vec3, r: [Vec3; 3]) -> Shape2;

    /// `shape` turned by `angle` radians about the origin, then moved by `shift`.
    fn placed(&self, shape: &Shape2, angle: f64, shift: Vec2) -> Shape2;

    /// The area of `shape`, mm².
    fn area(&self, shape: &Shape2) -> f64;

    /// The box round the outer rings of `shapes`, grown by `by` on every side.
    fn grown_bounds(&self, shapes: &[Shape2], by: f64) -> Bounds2;

    /// `count` rectangles `width` by `length`, the first with its low corner at `corner` moved by
    /// `offset`, each next one `gap` further along X.
    fn sheet_row(&self, corner: Vec2, offset: Vec2, width: f64, length: f64, gap: f64, count: usize) -> Vec<Shape2>;
}
