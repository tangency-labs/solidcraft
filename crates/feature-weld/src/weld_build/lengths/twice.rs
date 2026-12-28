//! Whether two welds lie on the same joint and side, however each was picked (B18-6: once by the
//! foot's edge, once by the two faces; B30-9: once all around, once along the tangent chain).
//! [`crate::weld::place_taken`] compares picks; this compares the runs the beads were laid along.

use solidcraft_kernel::Body;

use super::{ALONG, Path, RUNS_ON, arr, dot, halves, off_bead, paths, row_of, runs_along, two_beads, whole, whole_of};
use crate::weld::WeldSettings;
use crate::weld_build::{Asking, BuiltWeld, WeldEdit, WeldNotice};
use crate::weld_build::studs_apart::{Foot, foot};

/// The runs a weld was laid along, a fillet's two sides each its own, with its beads; of a stud weld,
/// which has none, its studs' feet, each with its stud's number.
pub struct LaidRuns {
    runs: Vec<(String, Path)>,
    feet: Vec<(u32, Foot)>,
    beads: Vec<Body>,
}

/// The runs of the weld `s`, laid on `parts` as `built`; none for a weld that runs along no path (a
/// spot, a plug, a stud) or lies along a sketch.
// shortcut: two crossing bars' bead has no run read here; read it from `crossing` when one is seen twice
pub fn laid_runs(s: &WeldSettings, parts: &[(&str, &Body)], built: BuiltWeld) -> LaidRuns {
    let _asking = Asking::start(parts);
    let task = WeldEdit::default().next_task();
    let side = |name: &str| WeldSettings { both_sides: false, side: name.to_owned(), ..s.clone() };
    let sides = if two_beads(s) {
        let (arrow, other) = halves(s, parts).unwrap_or_else(|| (side("arrow"), side("other")));
        vec![arrow, other]
    } else {
        vec![s.clone()]
    };
    let told = built.notices.iter().any(|n| matches!(n, WeldNotice::PathCourse { .. }));
    let mut runs = Vec::new();
    for one in sides.iter().filter(|one| runs_along(one, parts)) {
        // (a run is read along a whole bead only, never along a row's lengths)
        let found = if told || row_of(one, 0.0, false).is_none() {
            paths(one, parts, &task, false, &built)
        } else {
            whole(&whole_of(one), parts, &task, false).map(|w| w.paths.clone()).unwrap_or_default()
        };
        runs.extend(found.into_iter().map(|path| (one.weld_type.clone(), path)));
    }
    // (a stud left out has its number and no collar)
    let left_out = |n: &WeldNotice| if let WeldNotice::StudLeftOut { stud, .. } = n { Some(*stud) } else { None };
    let gone: Vec<u32> = built.notices.iter().filter_map(left_out).collect();
    let collars = (1_u32..).filter(|n| !gone.contains(n)).zip(&built.bodies).filter(|_| s.weld_type == "stud");
    let feet = collars.filter_map(|(n, collar)| Some((n, foot(collar)?))).collect();
    LaidRuns { runs, feet, beads: built.bodies }
}

impl LaidRuns {
    /// The studs of this stud weld whose foot would overlap one of `other`'s: its number, the other's, and by how
    /// much (mm).
    pub fn studs_over(&self, other: &Self) -> Vec<(u32, u32, f64)> {
        let over = |(n, one): &(u32, Foot)| other.feet.iter().find_map(|(there, two)| Some((*n, *there, one.over(two)?)));
        self.feet.iter().filter_map(over).collect()
    }

    /// Whether both welds lie along a stretch of one run: beads of one type, on the same joint and
    /// side. Not two that meet end to end, or cross at a corner, nor two rows whose lengths lie
    /// between each other's.
    pub fn on_same_joint(&self, other: &Self) -> bool {
        if !self.studs_over(other).is_empty() {
            return true;
        }
        let beads = [self.beads.as_slice(), other.beads.as_slice()];
        self.runs.iter().any(|(kind, one)| other.runs.iter().any(|(k, two)| k == kind && share(one, two, beads)))
    }
}

/// Whether both `beads` lie along a stretch where `one` and `two` run as one.
fn share(one: &Path, two: &Path, beads: [&[Body]; 2]) -> bool {
    // a bead is found up to ALONG past its end, so two that only meet share up to twice that, and
    // read in steps up to twice that again: a longer stretch is laid twice
    const MEET: f64 = 4.0 * ALONG;
    // the places where either run turns or a bead can end: between two of them nothing changes
    let mut at: Vec<f64> = one.points.iter().map(|p| p.0).collect();
    let ends = beads.into_iter().flatten().flat_map(Body::edge_faces_and_points).flat_map(|(_, points)| points).map(arr);
    let near = |p: [f64; 3]| Some(one.place(p)).filter(|(off, _)| *off <= ALONG * ALONG).map(|(_, s)| s);
    at.extend(two.points.iter().map(|p| p.1).chain(ends).filter_map(near));
    at.sort_by(f64::total_cmp);
    let both = |s: f64| {
        let p = one.at(s);
        let (off, t) = two.place(p);
        off <= ALONG * ALONG
            && one.way(s, true).zip(two.way(t, true)).is_some_and(|(u, v)| dot(u, v).abs() > RUNS_ON)
            && beads.iter().all(|b| off_bead(b, p) <= ALONG)
    };
    let mut run = 0.0;
    for [from, to] in at.windows(2).map(|w| [w[0], w[1]]).filter(|[from, to]| to - from > 1e-6) {
        run = if both(f64::midpoint(from, to)) { run + to - from } else { 0.0 };
        if run > MEET {
            return true;
        }
    }
    false
}
