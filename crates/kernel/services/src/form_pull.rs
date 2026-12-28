//! Forms Pull's kernel maths (main's #32523: solidcore-forms `form_cage::pull`, the landing of
//! Form points on a target at an offset, and `form_clearance`, the proof that the evaluated Form
//! keeps that offset and the search for the raises that make it): **unported**. scx's Forms
//! services (`scx_forms`) have neither, and the port takes Form maths from scx only (as Forms
//! Smooth, c16), so Pull refuses at its entry ([`unported`]) before any of this is reached.
//!
//! What is here is main's interface, so main's Pull command builds unchanged: its plain values
//! (moved as main has them) and its functions. Those that can refuse refuse as unported; the
//! others answer nothing, as main's own no-kernel build answers them, and are never reached past
//! [`unported`]. Only [`pull::point_normals`] answers: scx has it, and Thicken's tests use it.

use solidcraft_values::Vec3;

/// Why a Pull service did not answer: scx has no Pull maths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullUnported(pub &'static str);

impl std::fmt::Display for PullUnported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "unported (scx Helper): Form {}: scx's Forms services have no Pull (landing Form points on a body at an offset, and proving the offset over the evaluated Form) yet",
            self.0
        )
    }
}

impl std::error::Error for PullUnported {}

/// The refusal Pull starts with on the port: always, until scx has Pull's maths.
///
/// # Errors
/// [`PullUnported`], always.
pub fn unported() -> Result<(), PullUnported> {
    Err(PullUnported("Pull"))
}

/// Pull: Form points landed on a target body at an offset (main's `form_cage::pull`).
pub mod pull {
    use super::{PullUnported, Vec3};

    /// Largest offset from the target a pull accepts, in mm (main's bound).
    pub const MAX_OFFSET: f64 = 1_000.0;

    /// Which side of the target's material a measured point lies on.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Side {
        /// Outside the material (for an open target: off it).
        Outside,
        /// In the material.
        Inside,
        /// On the target, within its modelling tolerance.
        On,
    }

    /// What the caller measured at a point against the target's exact geometry.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Probe {
        /// The target's point nearest the measured point.
        pub foot: Vec3,
        /// The side of the material the measured point lies on.
        pub side: Side,
        /// The target's outward normal at the foot, where the caller has it.
        pub normal: Option<Vec3>,
    }

    /// The signed distance of a point from the target's material and where it grows fastest.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Distance {
        /// Distance from the material in mm, negative inside.
        pub value: f64,
        /// Unit direction in which the distance grows fastest.
        pub gradient: Vec3,
    }

    /// How a point is walked to its offset.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Aim {
        /// Along the distance's gradient.
        Nearest,
        /// Along this line, either way.
        Line(Vec3),
    }

    /// A point to land: where its walk starts and how it walks.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Start {
        /// Where the walk starts.
        pub point: Vec3,
        /// How it walks.
        pub aim: Aim,
    }

    /// Where a point landed.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Landing {
        /// At this point, measured at the offset.
        At(Vec3),
        /// No place at the offset was found; the nearest the walk came is this distance.
        Missed(f64),
        /// The target could not be measured where the walk went.
        Unmeasured,
    }

    /// Unported: nothing.
    #[must_use]
    pub fn signed_distance(_point: Vec3, _probe: Probe) -> Option<Distance> {
        None
    }

    /// Unported: nothing.
    #[must_use]
    pub fn side_probe(_point: Vec3, _foot: Vec3, _on_target: f64) -> Option<Vec3> {
        None
    }

    /// Unported.
    ///
    /// # Errors
    /// [`PullUnported`], always.
    pub fn first_guess(_point: Vec3, _foot: Vec3, _side: Side, _normal: Option<Vec3>, _offset: f64, _on_target: f64) -> Result<Vec3, PullUnported> {
        Err(PullUnported("pull"))
    }

    /// Unported: nothing.
    #[must_use]
    pub fn line_probes(_crossing: Vec3, _direction: Vec3, _on_target: f64) -> Option<[Vec3; 2]> {
        None
    }

    /// Unported: nothing.
    #[must_use]
    pub fn line_start(_crossing: Vec3, _direction: Vec3, _ahead: Side, _behind: Side, _offset: f64, _on_target: f64) -> Option<Vec3> {
        None
    }

    /// Unported: nothing.
    #[must_use]
    pub fn sheet_line_start(_point: Vec3, _crossing: Vec3, _direction: Vec3, _normal: Option<Vec3>, _on_target: f64) -> Option<Vec3> {
        None
    }

    /// Unported.
    ///
    /// # Errors
    /// [`PullUnported`], always.
    pub fn land<F>(_starts: &[Start], _offset: f64, _tolerance: f64, _measure: F) -> Result<Vec<Landing>, PullUnported>
    where
        F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
    {
        Err(PullUnported("pull"))
    }

    /// Unported.
    ///
    /// # Errors
    /// [`PullUnported`], always.
    pub fn raise_ways<F>(_landed: &[Start], _offset: f64, _measure: F) -> Result<Vec<Option<Vec3>>, PullUnported>
    where
        F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
    {
        Err(PullUnported("pull"))
    }

    /// The Form's unit normal at each of `points`, weighted by the areas of the faces round it;
    /// `None` for a point no face uses or whose faces cancel out (scx's
    /// `scx_forms::cage::pull::point_normals`).
    ///
    /// # Errors
    /// scx's refusal of a cage past its budget, a face of fewer than three corners, an index past
    /// the points or a corner that is not finite.
    pub fn point_normals(points: &[Vec3], faces: &[Vec<usize>]) -> Result<Vec<Option<Vec3>>, crate::FormsError> {
        let points: Vec<_> = points.iter().map(|p| scx_num::vector3d::Point3::new(p.x, p.y, p.z)).collect();
        let normals = scx_forms::cage::pull::point_normals(&points, faces)?;
        Ok(normals.into_iter().map(|n| n.map(|n| Vec3::new(n.x, n.y, n.z))).collect())
    }

    /// Unported: nothing.
    #[must_use]
    pub fn raised(_landed: &[Vec3], _ways: &[Vec3], _raises: &[f64]) -> Vec<Vec3> {
        Vec::new()
    }

    /// Unported: NaN, which no comparison passes.
    #[must_use]
    pub fn largest_move(_from: &[Vec3], _to: &[Vec3]) -> f64 {
        f64::NAN
    }

    /// Unported: no way.
    #[must_use]
    pub fn way_between(_from: Vec3, _to: Vec3) -> Option<Vec3> {
        None
    }

    /// Unported: false.
    #[must_use]
    pub fn crosses_target(_from: Vec3, _to: Vec3, _crossings: &[Vec3], _on_target: f64) -> bool {
        false
    }

    /// Unported: nothing.
    #[must_use]
    pub fn lever(_rest: &[(usize, Vec3)], _moved: &[(usize, Vec3)], _inverse: Option<(&[usize], &[Vec<f64>])>) -> Vec<(usize, Vec3)> {
        Vec::new()
    }
}

/// Whether a Form keeps an offset from a body over its whole evaluated surface (main's
/// `form_clearance`): its values. The proof itself is the kernel's (`Body::form_clearance`),
/// unported.
pub mod form_clearance {
    use super::{PullUnported, Vec3};

    /// The looks to begin with for all answers about one edit (main's bound).
    pub const MAX_LOOKS: usize = 1 << 20;

    /// Why nothing was proved.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Why {
        /// The work allowed was used up.
        WorkLimit,
        /// A face of the body has no form whose control points enclose it.
        TargetSurface,
        /// The body's own tolerance is too coarse for the offset and tolerance asked.
        TargetTolerance,
        /// The side of the material a part of the surface lies on was not decided.
        Side,
        /// The body is a sheet: at an offset of nothing it has no side to keep to.
        Sheet,
    }

    /// Proved kept, measured broken, or neither.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Answer {
        /// Proved for the whole surface asked about.
        Kept,
        /// A point of the surface was measured that does not keep it.
        Broken,
        /// Neither.
        Unproven(Why),
    }

    /// What is asked of the surface.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Want {
        /// The distance to keep from the material; negative: how deep to stay in it.
        pub offset: f64,
        /// How much of it may be missing.
        pub tolerance: f64,
    }

    /// How a Form stands against a body.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Clearance {
        /// Proved kept, measured broken, or neither.
        pub answer: Answer,
        /// Of the places measured the one that keeps the offset least: its signed distance and where.
        pub least: Option<(f64, Vec3)>,
    }

    /// The raises found.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Raises {
        /// Each raise in mm, none negative.
        pub raises: Vec<f64>,
        /// Whether nothing too low was found with them.
        pub enough: bool,
        /// How often the whole surface was looked at.
        pub rounds: usize,
    }

    /// A Form's control cage: the surface is its Catmull-Clark limit.
    #[derive(Clone, Debug, PartialEq)]
    pub struct FormCage {
        /// Control points in millimetres, in the Form's own space.
        pub points: Vec<Vec3>,
        /// The Form's origin and axes in the body's space.
        pub placement: (Vec3, [Vec3; 3]),
        /// Faces as cycles of point indices, wound alike.
        pub faces: Vec<Vec<usize>>,
        /// Creased edges by their ends, with their sharpness.
        pub edges: Vec<([usize; 2], f64)>,
        /// Creased vertices with their sharpness.
        pub vertices: Vec<(usize, f64)>,
    }

    impl FormCage {
        /// Unported: which faces move with a point.
        ///
        /// # Errors
        /// [`PullUnported`], always.
        pub fn moved_faces(&self, _points: &[usize]) -> Result<Vec<usize>, PullUnported> {
            Err(PullUnported("clearance"))
        }
    }
}
