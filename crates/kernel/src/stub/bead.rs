//! The stub build's weld beads, under the names the solidcore build's adapter gives them: the
//! plain values are `solidcore-weld-values`' (through kernel-api), and every bead and every read
//! of a part's edges, corners and joints is refused, as the stub builds and reads no geometry. The
//! adapter's `angle_between` has no caller and no stub twin: the name is solidcore's vector maths
//! (`cargo xtask maths-copies`).

pub use solidcraft_kernel_api::bead_values::{
    AngleRange, BeadFace, BeadStop, BeadStretch, Between, CutShort, End, HoleUnder, JointRead, Meet, MeetRead, Placed, PlacedStop, Run, Size,
    StopCause,
};

use super::body::{Body, refused};
use crate::Result;

const WHAT: &str = "a weld bead";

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

/// One weld's beads along `runs` of `body`, as one body.
///
/// # Errors
/// Always, in the stub build.
pub fn weld(_body: &Body, _runs: &[Run], _face: BeadFace, _spans: &[[f64; 2]], _within: &[Option<Vec<[f64; 2]>>], _ends: [End; 2]) -> Result<Body> {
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
) -> Result<(Body, Vec<PlacedStop>)> {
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
