//! Not upstream (#27516): the candidate pairs of [`meeting_planar_insets`] without testing
//! every pair of planar faces, and the cap test without scanning every planar face.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`MeetingIndex`] | none |
//!
//! **What stays as it was.** The pair loop of [`meeting_planar_insets`] tests, for each pair
//! of offset faces `(i, j)` in face order, the opposite normals over the faces' extent, the
//! gap of two walls, the cap, and then the overlap queries. The tests here are those, written
//! the same, run on the pairs a pre-filter lets through, in the same order: the pre-filter
//! only drops pairs the first two tests would drop. It never decides a pair.
//!
//! **The pre-filter.** A pair passes the opposite-normals test only where
//! `|ma + mb| <= tolerance / D`, `D` the largest absolute coordinate of the faces' joint box,
//! at least that of each face's own box. So the normal of `b` lies within `tolerance / D_b` of
//! `-ma`: faces are hashed by their normal into cells twice that wide, and the cells next to
//! the cell of `-ma` hold every such `b`. Within that cell the faces are sorted by their offset
//! `-(p . m)` along their own normal: where the normals are opposite within that bound,
//! `(pb - pa) . ma` differs from `u_b - u_a` by at most a few tolerances (no coordinate of a
//! point exceeds twice the largest absolute coordinate of its box), so the gap test
//! `|gap - 2 wall| <= tolerance` keeps a window of that offset, widened by a margin of eight
//! tolerances. A face whose numbers do not meet those assumptions (a value not finite, its
//! offset `p . m` and its reach `p . m + 2 wall` among them, a box inside out or empty, a point
//! with an absolute coordinate above twice the largest absolute coordinate of its box, a
//! tolerance too coarse for a cell to be narrow) is left out of the cells: it is tested against
//! every other face, and every face against it, as before. A face whose window of offsets does
//! not come out finite is tested against every later face too.
//!
//! **The cap.** A face `c` caps `(a, b)` where it shares an edge with each. Only the faces on
//! an edge of `a` can, so they are found from an index of edge to faces and the same test
//! decides each; the answer is the same for any order of faces, as the test is an `any`.

use std::collections::BTreeMap;

use super::p2::PlanarWall;
use crate::math::{Point3, Vec3};
use crate::topology::EdgeId;

/// No absolute coordinate of a face's point exceeds this many times the largest absolute
/// coordinate of its box.
const POINT_OUTSIDE_BOX: f64 = 2.0;
/// The widest angular bound `tolerance / D` that a normal cell is built for; a coarser one
/// leaves the face to the full scan.
const MAX_CELL: f64 = 1.0e-3;
/// The narrowest cell, so the cell indices stay far inside an `i64`.
const MIN_CELL: f64 = 1.0e-9;

/// What the pair search did, counted for the tests.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct MeetingCounts {
    /// Pairs of offset faces the opposite-normals test ran on.
    pub pairs: usize,
    /// Faces the cap test ran its depth test on.
    pub cap_scans: usize,
    /// Offset faces tested against every later face, as before the pre-filter.
    pub full_scans: usize,
}

/// The cells of the pre-filter.
struct Cells {
    /// Cell width.
    width: f64,
    /// Added to the window of offsets.
    margin: f64,
    /// The cells' faces, by normal cell, sorted by offset then index.
    by_normal: BTreeMap<[i64; 3], Vec<(f64, usize)>>,
    /// Offset faces left out of the cells.
    wild: Vec<usize>,
    /// Per face: whether it is in the cells.
    indexed: Vec<bool>,
}

/// The pair search over `walls` (see the module).
pub(super) struct MeetingIndex<'a> {
    walls: &'a [PlanarWall],
    tolerance: f64,
    wall: f64,
    /// `None` where the tolerance or the wall does not allow it: every pair is tested.
    cells: Option<Cells>,
    /// Face indices by edge, ascending.
    edge_faces: BTreeMap<EdgeId, Vec<usize>>,
    #[cfg(test)]
    counts: std::cell::Cell<MeetingCounts>,
}

fn cell_of(n: Vec3, width: f64) -> [i64; 3] {
    [n.x, n.y, n.z].map(|c| (c / width).floor() as i64)
}

fn finite3(p: Point3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

/// The face's `tolerance / D` where it can go in the cells, for an inset of `wall`.
fn cell_bound(w: &PlanarWall, tolerance: f64, wall: f64) -> Option<f64> {
    let (lo, hi) = (w.extent.min, w.extent.max);
    let sound = finite3(w.at)
        && finite3(w.inward)
        && finite3(lo)
        && finite3(hi)
        && lo.x <= hi.x
        && lo.y <= hi.y
        && lo.z <= hi.z
        && w.inward.length() <= 2.0;
    if !sound {
        return None;
    }
    // its offset and its reach, as the cells and the window compute them; finite coordinates
    // near the largest float can still overflow there
    let u = w.at.dot(w.inward);
    if !(u.is_finite() && (u + 2.0 * wall).is_finite()) {
        return None;
    }
    let size = w.extent.max_dimension();
    if !(size.is_finite() && size > 0.0 && w.at.max_dimension() <= POINT_OUTSIDE_BOX * size) {
        return None;
    }
    let bound = tolerance / size;
    (bound.is_finite() && bound <= MAX_CELL).then_some(bound)
}

impl<'a> MeetingIndex<'a> {
    /// The search over `walls`, for a B-rep of `tolerance` and an inset of `wall`.
    pub(super) fn new(walls: &'a [PlanarWall], tolerance: f64, wall: f64) -> Self {
        let mut edge_faces: BTreeMap<EdgeId, Vec<usize>> = BTreeMap::new();
        for (c, w) in walls.iter().enumerate() {
            for e in &w.edges {
                let faces = edge_faces.entry(*e).or_default();
                if faces.last() != Some(&c) {
                    faces.push(c);
                }
            }
        }
        let cells = if tolerance.is_finite() && tolerance > 0.0 && wall.is_finite() {
            Self::cells(walls, tolerance, wall)
        } else {
            None
        };
        Self {
            walls,
            tolerance,
            wall,
            cells,
            edge_faces,
            #[cfg(test)]
            counts: std::cell::Cell::default(),
        }
    }

    fn cells(walls: &[PlanarWall], tolerance: f64, wall: f64) -> Option<Cells> {
        let bounds: Vec<Option<f64>> = walls
            .iter()
            .map(|w| {
                if w.offset {
                    cell_bound(w, tolerance, wall)
                } else {
                    None
                }
            })
            .collect();
        let widest = bounds.iter().flatten().fold(MIN_CELL, |m, &b| m.max(b));
        let width = 2.0 * widest;
        let mut cells: BTreeMap<[i64; 3], Vec<(f64, usize)>> = BTreeMap::new();
        let mut wild = Vec::new();
        let mut indexed = Vec::new();
        let mut scale = 0.0f64;
        for (k, (w, bound)) in walls.iter().zip(&bounds).enumerate() {
            indexed.push(bound.is_some());
            if bound.is_some() {
                let offset = -w.at.dot(w.inward);
                scale = scale.max(w.at.max_dimension());
                cells
                    .entry(cell_of(w.inward, width))
                    .or_default()
                    .push((offset, k));
            } else if w.offset {
                wild.push(k);
            }
        }
        for members in cells.values_mut() {
            members.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        }
        let margin = 8.0 * tolerance + 1.0e-11 * (1.0 + scale);
        margin.is_finite().then_some(Cells {
            width,
            margin,
            by_normal: cells,
            wild,
            indexed,
        })
    }

    /// The indices `j > i` that may pair with offset face `i`, ascending.
    fn candidates(&self, i: usize) -> Vec<usize> {
        let (Some(a), Some(cells)) = (self.walls.get(i), self.cells.as_ref()) else {
            return self.every_later(i);
        };
        if !cells.indexed.get(i).copied().unwrap_or(false) {
            return self.every_later(i);
        }
        let u_a = a.at.dot(a.inward);
        let reach = u_a + 2.0 * self.wall;
        let (lo, hi) = (
            reach - self.tolerance - cells.margin,
            reach + self.tolerance + cells.margin,
        );
        if !(lo.is_finite() && hi.is_finite()) {
            return self.every_later(i);
        }
        let mut out: Vec<usize> = cells.wild.iter().copied().filter(|&j| j > i).collect();
        let [cx, cy, cz] = cell_of(-a.inward, cells.width);
        for dx in -1..=1i64 {
            for dy in -1..=1i64 {
                for dz in -1..=1i64 {
                    let key = [
                        cx.saturating_add(dx),
                        cy.saturating_add(dy),
                        cz.saturating_add(dz),
                    ];
                    let Some(members) = cells.by_normal.get(&key) else {
                        continue;
                    };
                    let start = members.partition_point(|&(u, _)| u < lo);
                    out.extend(
                        members
                            .iter()
                            .skip(start)
                            .take_while(|&&(u, _)| u <= hi)
                            .map(|&(_, j)| j)
                            .filter(|&j| j > i),
                    );
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Every face after `i`, as the pair loop before the pre-filter tested.
    fn every_later(&self, i: usize) -> Vec<usize> {
        #[cfg(test)]
        self.count(|c| c.full_scans += 1);
        (i + 1..self.walls.len()).collect()
    }

    /// The pairs `(j, gap)` with offset face `i` that the opposite-normals test, the gap test
    /// and the cap test keep, by ascending `j`.
    pub(super) fn pairs_with(&self, i: usize) -> Vec<(usize, f64)> {
        let Some(a) = self.walls.get(i).filter(|a| a.offset) else {
            return Vec::new();
        };
        let (pa, ma, ea) = (a.at, a.inward, a.extent);
        let mut kept = Vec::new();
        for j in self.candidates(i) {
            let Some(b) = self.walls.get(j).filter(|b| b.offset) else {
                continue;
            };
            #[cfg(test)]
            self.count(|c| c.pairs += 1);
            let (pb, mb, eb) = (b.at, b.inward, b.extent);
            // opposite to within the tolerance over both faces' extent
            if (ma + mb).length() * ea.union(&eb).max_dimension() > self.tolerance {
                continue;
            }
            let gap = (pb - pa).dot(ma);
            // the two insets land on one plane: where they cross instead (a rib or floor
            // thinner than two walls) the offset leaves that material solid and builds
            if !(gap > self.tolerance && (gap - 2.0 * self.wall).abs() <= self.tolerance) {
                continue;
            }
            if !self.capped(i, j, pa, ma, gap) {
                continue;
            }
            kept.push((j, gap));
        }
        kept
    }

    /// A planar face sharing an edge with both `a` and `b` whose interior lies strictly between
    /// their planes (the cap of the protrusion they bound: its edges with both are convex).
    fn capped(&self, a: usize, b: usize, pa: Point3, ma: Vec3, gap: f64) -> bool {
        self.any_cap(a, b, pa, ma, gap, false)
    }

    /// (solidcraft#37404) Whether offset faces `a` and `b`, a pair of [`Self::pairs_with`] with
    /// the gap `gap`, bound a protrusion: one of their caps has no corner further out than they. A
    /// face with a corner past either plane runs on beyond the two, as the top of a block does
    /// round a slot two walls from its side: its interior point tells nothing.
    pub(super) fn protrudes(&self, a: usize, b: usize, gap: f64) -> bool {
        self.walls
            .get(a)
            .is_some_and(|wa| self.any_cap(a, b, wa.at, wa.inward, gap, true))
    }

    /// Whether a face caps `a` and `b` ([`Self::capped`]); of one that is `whole`, its corners
    /// lie between their planes too.
    fn any_cap(&self, a: usize, b: usize, pa: Point3, ma: Vec3, gap: f64, whole: bool) -> bool {
        let (Some(wa), Some(wb)) = (self.walls.get(a), self.walls.get(b)) else {
            return false;
        };
        let tolerance = self.tolerance;
        // the faces on an edge of `a`; the test below is the whole of the original's
        for e in &wa.edges {
            let Some(faces) = self.edge_faces.get(e) else {
                continue;
            };
            for &c in faces {
                let Some(wc) = self.walls.get(c) else {
                    continue;
                };
                #[cfg(test)]
                self.count(|k| k.cap_scans += 1);
                let depth = (wc.at - pa).dot(ma);
                if depth > tolerance
                    && depth < gap - tolerance
                    && (!whole
                        || wc.corners.iter().all(|&corner| {
                            let depth = (corner - pa).dot(ma);
                            depth >= -tolerance && depth <= gap + tolerance
                        }))
                    && wc.edges.iter().any(|e| wb.edges.contains(e))
                {
                    return true;
                }
            }
        }
        false
    }

    #[cfg(test)]
    fn count(&self, f: impl FnOnce(&mut MeetingCounts)) {
        let mut c = self.counts.get();
        f(&mut c);
        self.counts.set(c);
    }

    /// What the searches did so far.
    #[cfg(test)]
    pub(super) fn counts(&self) -> MeetingCounts {
        self.counts.get()
    }
}

#[cfg(test)]
#[path = "meeting_index_reference.rs"]
mod reference;
#[cfg(test)]
#[path = "meeting_index_tests.rs"]
mod tests;
