//! Whether two welds lie on the same joint and side, however each was picked (B18-6: once by the
//! foot's edge, once by the two faces; B30-9: once all around, once along the tangent chain).
//! [`crate::weld::place_taken`] compares picks; this compares the runs the beads were laid along.

use solidcraft_kernel::{Body, BoolOp};

use super::{ALONG, Path, RUNS_ON, arr, dot, halves, off_bead, paths, row_of, runs_along, two_beads, whole, whole_of};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_build::studs_apart::{Foot, feet};
use crate::weld_build::{Asking, BuiltWeld, WeldEdit, WeldNotice, boxes_cross};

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
        let found = if told || (row_of(one, 0.0, false).is_none() && !one.pieces_left_out()) {
            paths(one, parts, &task, false, &built)
        } else {
            whole(&whole_of(one), parts, &task, false).map(|w| w.paths.clone()).unwrap_or_default()
        };
        runs.extend(found.into_iter().map(|path| (one.weld_type.clone(), path)));
    }
    // (a stud left out has its number and no collar)
    let left_out = |n: &WeldNotice| if let WeldNotice::StudLeftOut { stud, .. } = n { Some(*stud) } else { None };
    let gone: Vec<u32> = built.notices.iter().filter_map(left_out).collect();
    let studs = if s.weld_type == "stud" { feet(&built) } else { Vec::new() };
    let feet = (1_u32..).filter(|n| !gone.contains(n)).zip(studs).filter_map(|(n, foot)| Some((n, foot?))).collect();
    LaidRuns { runs, feet, beads: built.bodies }
}

impl LaidRuns {
    /// The studs of this stud weld whose foot would overlap one of `other`'s: its number, the other's, and by how
    /// much (mm).
    pub fn studs_over(&self, other: &Self) -> Vec<(u32, u32, f64)> {
        let over = |(n, one): &(u32, Foot)| other.feet.iter().find_map(|(there, two)| Some((*n, *there, one.over(two)?)));
        self.feet.iter().filter_map(over).collect()
    }

    /// The stud weld `s`, laid as this one, without the clicks on the studs numbered `gone`.
    pub fn without_studs(&self, s: &WeldSettings, gone: &[u32]) -> WeldSettings {
        let clicked = |p: &WeldPick| {
            let at = p.face.or(p.edge).or(p.point);
            at.is_some_and(|at| self.feet.iter().any(|(n, foot)| gone.contains(n) && foot.holds(at)))
        };
        let mut left = s.clone();
        left.picks.values_mut().for_each(|picks| picks.retain(|p| !clicked(p)));
        left.picks.retain(|_, picks| !picks.is_empty());
        left
    }

    /// Whether both welds lie along a stretch of one run: beads of one type, on the same joint and
    /// side. Not two that meet end to end, or cross at a corner, nor two rows whose lengths lie
    /// between each other's, nor the two sides of a bar standing on its edge: one line is the root of
    /// both corners there, and the beads only touch along it. Two stud welds: whether the foot
    /// of a stud of one overlaps one of the other's (#24180: "Two welds can't sit in the same place").
    pub fn on_same_joint(&self, other: &Self) -> bool {
        if !self.studs_over(other).is_empty() {
            return true;
        }
        let beads = [self.beads.as_slice(), other.beads.as_slice()];
        self.runs.iter().any(|(kind, one)| other.runs.iter().any(|(k, two)| k == kind && share(one, two, beads)))
            && self.beads.iter().any(|a| other.beads.iter().any(|b| overlap(a, b)))
    }

    /// Whether these beads lie along the runs of `other` wherever its own do (W125).
    pub fn covers(&self, other: &Self) -> bool {
        let beads = [self.beads.as_slice(), other.beads.as_slice()];
        !other.runs.iter().any(|(_, run)| {
            let missed = |s: f64| off_bead(beads[1], run.at(s)) <= ALONG && off_bead(beads[0], run.at(s)) > ALONG;
            longest(run, &[], beads, missed) > ALONG
        })
    }
}

/// Whether the beads `a` and `b` lie in one another, by the share that makes two crossing beads one
/// ([`crate::weld_build::crossings_joined`]). Where the kernel cannot say, they do: their runs are one.
fn overlap(a: &Body, b: &Body) -> bool {
    if !boxes_cross(a, b) {
        return false;
    }
    match solidcraft_kernel::boolean(a, b, BoolOp::Intersect) {
        Ok(None) => false,
        Ok(Some(common)) => match (a.volume_at(1e-9), b.volume_at(1e-9), common.volume_at(1e-9)) {
            (Some(u), Some(v), Some(shared)) => shared > 1e-3 * u.min(v),
            _ => true,
        },
        Err(_) => true,
    }
}

/// Whether both `beads` lie along a stretch where `one` and `two` run as one.
fn share(one: &Path, two: &Path, beads: [&[Body]; 2]) -> bool {
    // a bead is found up to ALONG past its end, so two that only meet share up to twice that, and
    // read in steps up to twice that again: a longer stretch is laid twice
    const MEET: f64 = 4.0 * ALONG;
    let both = |s: f64| {
        let p = one.at(s);
        let (off, t) = two.place(p);
        off <= ALONG * ALONG
            && one.way(s, true).zip(two.way(t, true)).is_some_and(|(u, v)| dot(u, v).abs() > RUNS_ON)
            && beads.iter().all(|b| off_bead(b, p) <= ALONG)
    };
    longest(one, &two.points, beads, both) > MEET
}

/// How long the longest stretch of `one` is on which `held` is true (mm), `turns` the points where another
/// run turns.
fn longest(one: &Path, turns: &[(f64, [f64; 3])], beads: [&[Body]; 2], held: impl Fn(f64) -> bool) -> f64 {
    // the places where either run turns or a bead can end: between two of them nothing changes
    let mut at: Vec<f64> = one.points.iter().map(|p| p.0).collect();
    let ends = beads.into_iter().flatten().flat_map(Body::edge_faces_and_points).flat_map(|(_, points)| points).map(arr);
    let near = |p: [f64; 3]| Some(one.place(p)).filter(|(off, _)| *off <= ALONG * ALONG).map(|(_, s)| s);
    at.extend(turns.iter().map(|p| p.1).chain(ends).filter_map(near));
    at.sort_by(f64::total_cmp);
    let (mut run, mut most) = (0.0_f64, 0.0_f64);
    for [from, to] in at.windows(2).map(|w| [w[0], w[1]]).filter(|[from, to]| to - from > 1e-6) {
        run = if held(f64::midpoint(from, to)) { run + to - from } else { 0.0 };
        most = most.max(run);
    }
    most
}
