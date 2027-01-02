//! Where two fillets of unlike size end at one sharp outside corner of an upright part (#24180 W246): the larger one goes round the
//! corner at its full size and comes down to the smaller one along the side behind it, with no crease at either end
//! ([`cad_geom::ring_section::RoundAndDown`]). Whichever of the two is the later one lays it: the smaller one's bead stays as it is,
//! and the way down lies over its start.

use cad_geom::ring_section::{RoundAndDown, Shape, Toes};
use solidcraft_kernel::Body;

use super::{TOUCH, arr, foot};
use crate::weld_fillet::{AtCorner, LaidJoint, on_one_floor};

/// The most of a side's length that the way down takes: there is room for one from each end, and a piece of the side as it is between them.
const MOST_OF_A_SIDE: f64 = 0.4;

/// The larger of two beads where it goes round the corner they end at and down to the smaller one.
pub(super) struct Round {
    ring: RoundAndDown,
    up: [f64; 3],
    /// How far along the smaller one it comes down.
    long: f64,
}

impl Round {
    /// What it lays beside the smaller bead; `whole`: that one's start with it.
    pub(super) fn piece(&self, whole: bool) -> Option<Body> {
        foot::of_faces(self.ring.faces(self.long, whole)?, self.up)
    }
}

/// How the larger of the two beads laid along `a` and `b` goes round the corner they end at and down to the smaller one, over as much of that
/// one's length as the larger bead is high. `beads`: those along `a`, then those along `b`. `None` where neither of them is the smaller,
/// a wall leans, or the one's face does not lie behind the other's.
pub(super) fn round(a: &LaidJoint, b: &LaidJoint, beads: [&[Body]; 2]) -> Option<Round> {
    let (floor, up, sides) = on_one_floor(a, b)?;
    let [one, two] = &sides;
    let larger = |p: &AtCorner, q: &AtCorner| {
        let more = [0, 1].map(|k| p.legs[k] - q.legs[k]);
        more.iter().all(|more| *more > -1e-9) && more.iter().any(|more| *more > TOUCH)
    };
    let (large, small, under) = match (larger(one, two), larger(two, one)) {
        (true, false) => (one, two, beads[1]),
        (false, true) => (two, one, beads[0]),
        _ => return None,
    };
    let toes = |side: &AtCorner| Toes::new([0.0, 1.0], side.legs, &Shape { bow: side.bow, run_out: None, tip: false });
    let walls = [(*large.wall.first()?, large.out), (*small.wall.first()?, small.out)];
    let ring = RoundAndDown::new(floor, up, walls, [toes(large)?, toes(small)?])?;
    // (a bead that turns the side's other corner already reaches past the side's end)
    let bead = under.iter().flat_map(|bead| bead.lumps().unwrap_or_default()).find_map(|bead| {
        let points: Vec<[f64; 3]> = bead.edge_faces_and_points().into_iter().flat_map(|(_, points)| points).map(arr).collect();
        ring.goes_on(&points, TOUCH)
    });
    let long = bead?.min(ring.goes_on(&small.wall, TOUCH)?);
    ring.holds().then(|| Round { ring, up, long: large.legs[0].min(MOST_OF_A_SIDE * long) })
}
