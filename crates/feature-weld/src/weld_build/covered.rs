//! How far a fillet in the corner of two flat faces' planes ([`super::corner_fillet`]) runs: where both
//! faces lie beside the corner under its legs. A face's whole reach along the corner is no measure: the
//! far end of a leaning or stepped wall, or the sheet under a tab, goes on past the corner, and the bead
//! ran on into the air with it (#24180 B1-1, B1-2, B7-1, B9-1).

use cad_geom::track::{self, Track};
use solidcraft_kernel::{Body, EdgeCurveKind};

use super::{DEFAULT_REACH_MM, TOUCH, arr, direct, dot, vsub};

/// How far off its nearest place to the corner a face is asked whether it lies there (mm).
const BESIDE: f64 = 2.0 * TOUCH;
/// The shortest stretch a bead is laid on (mm), a straight corner's own least.
const LEAST: f64 = 0.1;

/// One face of the corner: its part, the way in it square from the corner, and the leg laid on it.
pub(super) struct Side<'a> {
    pub(super) body: &'a Body,
    pub(super) face: usize,
    pub(super) way: [f64; 3],
    pub(super) leg: f64,
}

impl Side<'_> {
    /// The places where an edge of the face crosses `line`. `None` where an edge has no curve to read.
    fn crossings(&self, line: &Track) -> Option<Vec<f64>> {
        let face = u32::try_from(self.face).ok()?;
        // (`Body::edge_faces_and_points` runs its lines this close to a curved edge)
        let chord = (self.body.size() * 1e-3).max(1e-4);
        let mut out = Vec::new();
        for (e, (faces, points)) in self.body.edge_faces_and_points().iter().enumerate() {
            let points: Vec<[f64; 3]> = points.iter().map(|&p| arr(p)).collect();
            let straight = matches!(self.body.edge_curve_kind(e), EdgeCurveKind::Line);
            if faces.contains(&face) && line.may_cross(&points, straight, chord) {
                let curve = self.body.edge_curve(e)?;
                out.extend(line.crossings(straight, curve.interval(), |t| curve.point(t).map(arr))?);
            }
        }
        Some(out)
    }

    /// The stretches between `ends` where the face lies `off` from the corner (through `root` along the
    /// unit `along`). `None` where an edge cannot be read.
    fn held(&self, root: [f64; 3], along: [f64; 3], ends: [f64; 2], off: f64) -> Option<Vec<[f64; 2]>> {
        let line = Track::Straight { root, along, way: self.way, off };
        let pieces = track::pieces(self.crossings(&line)?, Some(ends), LEAST);
        let on_face = |&[a, b]: &[f64; 2]| {
            let middle = line.at(0.5 * (a + b));
            self.body.point_lies_on_face(self.face, middle.into(), 1e-3).ok().flatten().is_some()
        };
        let held: Vec<bool> = pieces.iter().map(on_face).collect();
        Some(track::stretches(&pieces, &held, false, LEAST))
    }

    /// The stretches the face lies beside the corner along: under the middle of the leg (else under its
    /// toe; else, over a groove, where the face comes nearest the corner). An opening under the leg that ends short of
    /// the corner is run on over, at an end too: up to where the face ends beside the corner. Where the face's own edge
    /// falls to that end instead (a rim or an end at a slant) the end is drawn in, by a leg at most, to where the toe
    /// has the face beside it; so it is to where the root has.
    fn runs(&self, root: [f64; 3], along: [f64; 3], ends: [f64; 2]) -> Option<Vec<[f64; 2]>> {
        let face = u32::try_from(self.face).ok()?;
        let edges = self.body.edge_faces_and_points();
        let nearest = edges
            .iter()
            .filter(|(faces, _)| faces.contains(&face))
            .flat_map(|(_, points)| points)
            .map(|p| dot(vsub(arr(*p), root), self.way))
            .fold(f64::INFINITY, f64::min);
        let toe = self.held(root, along, ends, 0.98 * self.leg)?;
        let near = self.held(root, along, ends, nearest.max(0.0) + BESIDE)?;
        let mut runs = self.held(root, along, ends, 0.5 * self.leg)?;
        if runs.is_empty() {
            runs.clone_from(&toe);
        }
        if runs.is_empty() {
            return Some(near);
        }
        let mut joined: Vec<[f64; 2]> = Vec::new();
        for run in runs {
            match joined.last_mut() {
                Some(last) if near.iter().any(|r| r[0] <= last[1] && r[1] >= run[0]) => last[1] = run[1],
                _ => joined.push(run),
            }
        }
        // the first and the last place of `line` beside a run
        let beside = |line: &[[f64; 2]], [from, to]: [f64; 2]| {
            let mut held = line.iter().filter(|r| r[1] > from && r[0] < to);
            let first = held.next()?;
            Some([first[0], held.next_back().unwrap_or(first)[1]])
        };
        let outline = direct::outline_beside(self.body, self.face, [root, along, self.way]);
        let falls = |ends: [f64; 2]| outline.as_ref().is_none_or(|edges| track::falls_to_end(edges, ends, 0.98 * self.leg, TOUCH).is_some());
        for run in &mut joined {
            let mut own = [true; 2];
            if let Some([from, to]) = beside(&near, *run) {
                own = [falls([from, f64::INFINITY]), falls([f64::NEG_INFINITY, to])];
                *run = [if own[0] { run[0] } else { run[0].min(from) }, if own[1] { run[1] } else { run[1].max(to) }];
            }
            for (line, [start, end]) in [(&toe, own), (&near, [true; 2])] {
                let Some([from, to]) = beside(line, *run) else { continue };
                if start && (0.0..=self.leg).contains(&(from - run[0])) {
                    run[0] = from;
                }
                if end && (0.0..=self.leg).contains(&(run[1] - to)) {
                    run[1] = to;
                }
            }
        }
        Some(joined)
    }
}

/// Whether the face of `side` lies `off` out from the corner somewhere along `runs` of it: over an opening beside that a
/// toe there runs on.
pub(super) fn rests(side: &Side, root: [f64; 3], along: [f64; 3], runs: &[[f64; 2]], off: f64) -> bool {
    runs.iter().any(|run| side.held(root, along, *run, off).is_some_and(|held| !held.is_empty()))
}

/// The stretches between `ends` along the corner (through `root` along the unit `along`) that the faces
/// of both `sides` lie beside, in order. `None` where there is none.
pub(super) fn shared(sides: &[Side; 2], root: [f64; 3], along: [f64; 3], ends: [f64; 2]) -> Option<Vec<[f64; 2]>> {
    let (a, b) = (sides[0].runs(root, along, ends)?, sides[1].runs(root, along, ends)?);
    let both = a.iter().flat_map(|p| b.iter().map(move |q| [p[0].max(q[0]), p[1].min(q[1])]));
    let runs: Vec<[f64; 2]> = both.filter(|[from, to]| to - from > LEAST).collect();
    (!runs.is_empty()).then_some(runs)
}

/// Whether the flat `faces` of two parts (each its part, its face and a point of it) face each other across a
/// slit at their corner: one ends there at a wall turned squarely to the other, a gap of touching or
/// more off it (a tab in its slot, a web's foot over its plate). The parts may touch elsewhere, at the
/// tab's shoulders: the joint is the gap builder's, no groove for a fillet to lie over.
pub(super) fn across_a_slit(parts: &[(&str, &Body)], faces: [(usize, usize, [f64; 3]); 2]) -> bool {
    let normal = |i: usize, f: usize| parts[i].1.face_plane_normal(f).ok().flatten().map(|n| n.value);
    let [a, b] = faces;
    [(a, b), (b, a)].into_iter().any(|((part, face, _), (other, over, at))| {
        let (Some(n), Some(m), Ok(own)) = (normal(part, face), normal(other, over), u32::try_from(face)) else { return false };
        let body = parts[part].1;
        // (in front of the other face, no farther than joints are looked for)
        let beside = |p: [f64; 3]| (TOUCH..=DEFAULT_REACH_MM).contains(&dot(vsub(p, at), m));
        let turned = |f: u32| f != own && normal(part, f as usize).is_some_and(|k| dot(k, m) < -0.999);
        // (an edge along the corner, not one across it)
        dot(n, m).abs() < 0.999
            && body
                .edge_faces_and_points()
                .iter()
                .any(|(fs, points)| fs.contains(&own) && fs.iter().any(|&f| turned(f)) && points.len() > 1 && points.iter().all(|p| beside(arr(*p))))
    })
}
