//! The stub build's weld beads, under the names the solidcore build's adapter gives them: the
//! plain values are `solidcore-weld-values`' (through kernel-api), and every bead and every read
//! of a part's edges, corners and joints is refused, as the stub builds and reads no geometry. The
//! adapter's `angle_between` has no caller and no stub twin: the name is solidcore's vector maths
//! (`cargo xtask maths-copies`).

pub use solidcraft_kernel_api::bead_values::{
    AngleRange, BeadFace, BeadStop, BeadStretch, Between, CutShort, End, HoleUnder, JointRead, Meet, MeetRead, Placed, PlacedStop, Run, Size,
    StopCause, ToeUnproved,
};

use super::body::{Body, refused};
use crate::Result;

const WHAT: &str = "a weld bead";

/// What [`weld_among`] gives, as the adapter's.
pub type BuiltAmong = (Body, Vec<PlacedStop>, Vec<CornerRead>, Vec<ToeUnproved>);

/// How two beads round an outside corner meet, as the adapter's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum OutsideCorner {
    /// Wrapped round it.
    #[default]
    Wrap,
    /// Mitred to a sharp point.
    Mitre,
}

/// How each outside corner of two beads meets, single corners picked, as the adapter's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutsideCorners {
    /// The corners not in `at`.
    pub all: OutsideCorner,
    /// Single corners: a point at the corner and how that corner meets.
    pub at: Vec<([f64; 3], OutsideCorner)>,
    /// Read every outside corner of two beads back.
    pub read: bool,
}

impl From<OutsideCorner> for OutsideCorners {
    fn from(all: OutsideCorner) -> Self {
        Self { all, ..Self::default() }
    }
}

/// An outside corner of two beads as built, as the adapter's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerRead {
    /// The corner's point.
    pub at: [f64; 3],
    /// Mitred; else wrapped.
    pub mitred: bool,
    /// A mitre builds here.
    pub mitre_builds: bool,
}

/// Why a fillet weld's bead stops short of its edge's end, as the adapter's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopCause {
    /// The faces open past the weld's limit.
    Angle,
    /// A toe at the weld's legs runs off its face.
    LegOffFace,
}

/// Where a bead's stretch stops short of its edge's end, and why, as the adapter's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeadStop {
    /// The angle (radians) between the faces at the stop.
    pub angle: f64,
    /// Why the bead stops there.
    pub cause: StopCause,
}

/// A stretch of an edge a bead may run on, and its stops, as the adapter's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeadStretch {
    /// `[from, to]` fractions of the edge's length from its start.
    pub span: [f64; 2],
    /// The stop at each end; none at an end of the edge itself.
    pub stops: [Option<BeadStop>; 2],
}

/// Where a bead of [`weld_among`] stops short on one of its joints, as the adapter's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedStop {
    /// The placed joint's index in the call's joints.
    pub placed: usize,
    /// Where the bead stops, as a fraction of the joint's length; `None` for a joint left out.
    pub at: Option<f64>,
    /// The angle there and why the bead stops.
    pub stop: BeadStop,
}

/// Joints meeting end to end as one path, as the adapter's.
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    /// Each joint's index in the path's order, and whether the path runs against it.
    pub order: Vec<(usize, bool)>,
    /// The path's length.
    pub length: f64,
    /// The path's start and end.
    pub ends: [[f64; 3]; 2],
}

/// The path joints make end to end: `None` in the stub build, which reads no joint to chain.
#[must_use]
pub fn chain(_ends: &[[[f64; 3]; 2]], _lengths: &[f64], _reach: f64) -> Option<Chain> {
    None
}

/// Each joint's share of `spans` along a [`Chain`]: none, as the stub build makes no chain.
#[must_use]
pub fn chain_stretches(_chain: &Chain, lengths: &[f64], _spans: &[[f64; 2]]) -> Vec<Option<Vec<[f64; 2]>>> {
    vec![Some(Vec::new()); lengths.len()]
}

/// The point at a fraction of a [`Chain`]'s path: its end, as the stub build makes no chain.
#[must_use]
pub fn chain_point(chain: &Chain, _paths: &[Vec<[f64; 3]>], _lengths: &[f64], _at: f64) -> [f64; 3] {
    chain.ends[1]
}

/// Where on a [`Chain`]'s path a point lies: its start, as the stub build makes no chain.
#[must_use]
pub fn chain_place(_chain: &Chain, _paths: &[Vec<[f64; 3]>], _lengths: &[f64], _p: [f64; 3]) -> f64 {
    0.0
}

/// The least and the greatest angle between the faces of a bead's corner along edge `edge`.
///
/// # Errors
/// Always, in the stub build.
pub fn angle_range(_body: &Body, _edge: usize, _faces: Option<[usize; 2]>) -> Result<AngleRange> {
    refused(WHAT)
}

/// The stretches of `run`'s edge a bead builds along when it stops past `max_angle` or where a
/// toe runs off its face.
///
/// # Errors
/// Always, in the stub build.
pub fn run_stretches(_body: &Body, _run: &Run, _face: BeadFace, _max_angle: f64) -> Result<Vec<BeadStretch>> {
    refused(WHAT)
}

/// The edges of `body` through `points`.
///
/// # Errors
/// Always, in the stub build.
pub fn edges_at(_body: &Body, _points: &[[f64; 3]]) -> Result<Vec<usize>> {
    refused(WHAT)
}

/// The edge of `body` at `point`.
///
/// # Errors
/// Always, in the stub build: it reads no edge, so it cannot say that none is near.
pub fn edge_near(_body: &Body, _point: [f64; 3]) -> Result<Option<usize>> {
    refused(WHAT)
}

/// The inside corners a bead can lie in at edge `edge` of `body`.
///
/// # Errors
/// Always, in the stub build.
pub fn corners(_body: &Body, _edge: usize) -> Result<Vec<[usize; 2]>> {
    refused(WHAT)
}

/// The angle between the faces of a bead's corner at edge `edge`.
///
/// # Errors
/// Always, in the stub build.
pub fn angle(_body: &Body, _edge: usize, _faces: Option<[usize; 2]>) -> Result<f64> {
    refused(WHAT)
}

/// One weld's beads along `runs` of `body`, as one body.
///
/// # Errors
/// Always, in the stub build.
pub fn weld(
    _body: &Body,
    _runs: &[Run],
    _face: BeadFace,
    _spans: &[[f64; 2]],
    _within: &[Option<Vec<[f64; 2]>>],
    _ends: [End; 2],
    _corner: &OutsideCorners,
) -> Result<(Body, Vec<CornerRead>, Vec<ToeUnproved>)> {
    refused(WHAT)
}

/// One weld's beads along `joints` among separate parts, as one body, and where the joints with
/// a limit in `stops` stop.
///
/// # Errors
/// Always, in the stub build.
pub fn weld_among(
    _parts: &[&Body],
    _joints: &[Placed],
    _face: BeadFace,
    _spans: &[[f64; 2]],
    _ends: [End; 2],
    _stops: &[Option<f64>],
    _along: &[Option<Vec<[f64; 2]>>],
    _corner: &OutsideCorners,
) -> Result<BuiltAmong> {
    refused(WHAT)
}

/// The piece round an outside corner between two beads laid apart, each of its own size and face.
///
/// # Errors
/// Always, in the stub build.
pub fn corner_between(_parts: &[&Body], _beads: [(Placed, BeadFace); 2], _round: Option<[usize; 2]>) -> Result<Body> {
    refused(WHAT)
}

/// The toes of `joints`' beads among `parts` that lie over a hole of their face.
///
/// # Errors
/// Always, in the stub build: it reads no face.
pub fn holes_under(_parts: &[&Body], _joints: &[Placed], _face: impl Into<BeadFace>, _spans: &[[f64; 2]]) -> Result<Vec<HoleUnder>> {
    refused(WHAT)
}

/// How many stretches the joints `each` make, joints whose ends meet within `reach` one stretch,
/// and their length in all: plain maths on values already read, the solidcore build's own
/// (`cad_geom::chain::stretches`).
#[must_use]
pub fn stretches(each: &[JointRead], reach: f64) -> (usize, f64) {
    let ends: Vec<[[f64; 3]; 2]> = each.iter().map(|j| j.ends).collect();
    let lengths: Vec<f64> = each.iter().map(|j| j.length).collect();
    cad_geom::chain::stretches(&ends, &lengths, reach)
}

/// The angle of a joint found between two parts' faces.
///
/// # Errors
/// Always, in the stub build.
pub fn meet_angle(_parts: &[&Body], _meet: &Meet) -> Result<Option<f64>> {
    refused(WHAT)
}

/// What a joint found between two parts' faces reads as.
///
/// # Errors
/// Always, in the stub build.
pub fn meet_read(_parts: &[&Body], _meet: &Meet) -> Result<Option<MeetRead>> {
    refused(WHAT)
}

/// A bead's legs and its effective throat for `size` between faces at `angle`: `None` in the stub
/// build, which has no bead for any angle or size.
#[must_use]
pub fn legs_and_throat(_size: Size, _angle: f64, _face: impl Into<BeadFace>) -> Option<([f64; 2], f64)> {
    None
}

/// Whether two parts' faces meet as a tee at `at`.
///
/// # Errors
/// Always, in the stub build.
pub fn is_tee(_parts: &[&Body], _bodies: [usize; 2], _faces: [usize; 2], _at: [f64; 3], _reach: f64) -> Result<bool> {
    refused(WHAT)
}
