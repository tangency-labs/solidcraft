//! Inside corners the kernel's contact search leaves out. It asks whether the face an edge lies on
//! goes on beside the edge at the middle of the run alone, so an opening in that face which ends
//! just at the rising face there (a slot flush with a web, a hole touching its foot) took the whole
//! joint away, and only the flush stretch over the opening was left. Here each piece of the run is
//! asked. The run given is the whole one, over the opening too, as it is given for an opening off
//! the middle: the bead's builder cuts it there and tells the stretch left out.

use cad_geom::run;
use cad_values::Vec3;
use solidcraft_kernel::{Body, Contact, ContactKind, affine, datum, profiles};

use super::DEFAULT_REACH_MM;

const O: [f64; 3] = [0.0; 3];

/// How many tolerances off an edge a face is looked for beside it, as the kernel's contact search
/// does: nearer, a point past the face's edge still counts as on the face.
const OFF_EDGE: f64 = 10.0;

/// A flat face: its outward unit normal, a point of its plane, the box round its edges.
type Flat = ([f64; 3], [f64; 3], [[f64; 3]; 2]);

/// The inside corners between `parts` within `reach` that are not in `found`, the contacts the
/// kernel gave: a straight edge of one part on a flat face of the other which goes on beside the
/// edge over a stretch longer than `reach` ([`DEFAULT_REACH_MM`] at most; a shorter one is no place
/// for a weld, as in a corner closed within the reach). A read that fails gives no corner.
pub(super) fn corners_cut_open(parts: [&Body; 2], found: &[Contact], reach: f64, tol: f64) -> Vec<Contact> {
    let mut out: Vec<Contact> = Vec::new();
    let Ok(zone) = profiles::zone_tolerance() else { return out };
    let by = OFF_EDGE * tol.max(zone);
    let edges = parts.map(|p| p.edge_faces_and_points());
    let [a, b] = [0, 1].map(|k| bounds(edges[k].iter().flat_map(|(_, points)| points.iter().map(|&p| -> [f64; 3] { p.into() }))));
    if beyond(a, b, reach) {
        return out;
    }
    let flats = [0, 1].map(|k| flats(parts[k], &edges[k]));
    for (x, y) in [(0, 1), (1, 0)] {
        for (edge, (faces, points)) in edges[x].iter().enumerate() {
            let (&[f0, f1], Some(&p0), Some(&p1)) = (faces.as_slice(), points.first(), points.last()) else { continue };
            let beside = [f0 as usize, f1 as usize];
            let [Some((m0, ..)), Some((m1, ..))] = beside.map(|f| flats[x].get(f).copied().flatten()) else { continue };
            let ends: [[f64; 3]; 2] = [p0.into(), p1.into()];
            let way = affine::parallelogram_point(ends[1], ends[0], O, -1.0, 0.0);
            let length = affine::distance_along(O, way, way).sqrt();
            if length.is_nan() || length <= tol {
                continue;
            }
            for (face, on) in flats[y].iter().enumerate() {
                let Some((n, o, rim)) = *on else { continue };
                // the face beside the edge that faces this one most lies against it, the other rises
                let (d0, d1) = (affine::distance_along(O, n, m0), affine::distance_along(O, n, m1));
                let (rising, nr, nc) = if d0 <= d1 { (beside[1], m1, m0) } else { (beside[0], m0, m1) };
                if d0.min(d1) >= 0.0 || d0.max(d1) <= d0.min(d1) {
                    continue;
                }
                let heights = ends.map(|p| affine::distance_along(o, n, p));
                if heights.iter().all(|h| *h > reach) || heights.iter().all(|h| *h < -reach) {
                    continue;
                }
                let foot = [0, 1].map(|k| affine::parallelogram_point(ends[k], n, O, -heights[k], 0.0));
                if beyond(bounds(foot.into_iter()), rim, tol) {
                    continue;
                }
                // the runs of this corner found already, from either part's edge
                let on = [(y, face), (x, rising)];
                let same = |c: &&Contact| c.kind == ContactKind::InsideCorner && (c.faces == on || c.faces == [on[1], on[0]]);
                let along = |p: [f64; 3]| affine::distance_along(ends[0], way, p) / (length * length);
                let there: Vec<[f64; 2]> = found
                    .iter()
                    .chain(&out)
                    .filter(same)
                    .map(|c| {
                        let [s, e] = c.run.map(along);
                        [s.min(e).max(0.0), s.max(e).min(1.0)]
                    })
                    .collect();
                if there.iter().map(|[s, e]| (e - s).max(0.0)).sum::<f64>() * length >= length - tol {
                    continue;
                }
                let (Some(rise), Some(under)) = (inward(ends, nr, nc), inward(ends, nc, nr)) else { continue };
                if affine::distance_along(O, n, rise) <= 0.0 {
                    continue;
                }
                let under = affine::parallelogram_point(under, n, O, -affine::distance_along(O, n, under), 0.0);
                let Some(under) = affine::directed_unit(under) else { continue };
                let Some(air) = affine::directed_unit(affine::parallelogram_point(rise, under, O, -1.0, 0.0)) else { continue };
                // a straight edge, the rising face going up from it (at a corner inside its own part it
                // goes the other way)
                let up = affine::parallelogram_point(at(ends, 0.5), rise, O, by, 0.0);
                if datum::edge_line(parts[x], edge).is_err() || !lies_on(parts[x], rising, up, tol) {
                    continue;
                }
                let corner = Corner { part: parts[y], face, n, foot, heights, under, air, length, by, tol };
                for piece in corner.runs(reach.min(DEFAULT_REACH_MM).max(tol)) {
                    if there.iter().any(|[s, e]| (e.min(piece[1]) - s.max(piece[0])) * length > tol) {
                        continue;
                    }
                    let (path, gap) = run::cut(ends, heights, piece);
                    if gap.iter().all(|g| g.abs() <= reach) {
                        out.push(Contact { kind: ContactKind::InsideCorner, faces: on, edge: (x, edge), run: path, arc: None, gap, air });
                    }
                }
            }
        }
    }
    out
}

/// An edge of one part over flat face `face` of `part`, to be read along its length.
struct Corner<'a> {
    part: &'a Body,
    face: usize,
    /// The face's outward unit normal.
    n: [f64; 3],
    /// The edge's ends dropped onto the face's plane, and how high over it they stand.
    foot: [[f64; 3]; 2],
    heights: [f64; 2],
    /// The unit way along the face under the edge's own part, and into the corner's open space.
    under: [f64; 3],
    air: [f64; 3],
    length: f64,
    /// How far off the edge's line and under the face the part is looked for.
    by: f64,
    tol: f64,
}

impl Corner<'_> {
    /// The runs along the edge, as fractions of it, where the part lies under the edge or beside it,
    /// each with the face going on beside the edge over a stretch longer than `shortest`.
    fn runs(&self, shortest: f64) -> Vec<[f64; 2]> {
        let line = |open: bool| run::off_corner(run::off_corner(self.foot, self.n, self.by, true), self.under, self.by, open);
        let mut open = self.held(line(true));
        let beside = run::off_corner(self.foot, self.under, self.by, true);
        open.retain(|&[s, e]| (e - s) * self.length > shortest && lies_on(self.part, self.face, at(beside, (s + e) / 2.0), self.tol));
        if open.is_empty() {
            return Vec::new();
        }
        let slack = self.tol / self.length;
        let mut all = self.held(line(false));
        all.extend(&open);
        all.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut runs: Vec<[f64; 2]> = Vec::new();
        for [s, e] in all {
            match runs.last_mut() {
                Some(last) if s <= last[1] + slack => last[1] = last[1].max(e),
                _ => runs.push([s, e]),
            }
        }
        runs.retain(|[s, e]| open.iter().any(|[a, b]| *a >= s - slack && *b <= e + slack));
        runs
    }

    /// Where along `line` the part's material is, as fractions of it.
    fn held(&self, line: [[f64; 3]; 2]) -> Vec<[f64; 2]> {
        let Ok(free) = self.part.open_stretches(line, self.heights, self.air, self.tol) else { return Vec::new() };
        let (mut held, mut from) = (Vec::new(), 0.0);
        for stretch in free {
            if stretch.t[0] > from {
                held.push([from, stretch.t[0]]);
            }
            from = stretch.t[1];
        }
        if from < 1.0 {
            held.push([from, 1.0]);
        }
        held
    }
}

/// The flat faces of `body` by their index, None for one that is not flat; `edges` the body's own
/// ([`Body::edge_faces_and_points`]).
fn flats(body: &Body, edges: &[(Vec<u32>, Vec<Vec3>)]) -> Vec<Option<Flat>> {
    let mut rims: Vec<Vec<[f64; 3]>> = vec![Vec::new(); body.face_count()];
    for (faces, points) in edges {
        for &f in faces {
            if let Some(rim) = rims.get_mut(f as usize) {
                rim.extend(points.iter().map(|&p| -> [f64; 3] { p.into() }));
            }
        }
    }
    let flat = |(f, rim): (usize, Vec<[f64; 3]>)| -> Option<Flat> {
        let p = body.planar_face(f)?;
        Some((run::across([O, p.x.into()], p.y.into())?, p.origin.into(), bounds(rim.into_iter())))
    };
    rims.into_iter().enumerate().map(flat).collect()
}

/// The unit way from the edge `ends` into its flat face of normal `own`, the edge an outside one of
/// its part and `other` the normal of the face across it.
fn inward(ends: [[f64; 3]; 2], own: [f64; 3], other: [f64; 3]) -> Option<[f64; 3]> {
    let way = run::across(ends, own)?;
    let out = affine::distance_along(O, other, way);
    (out.abs() > 1e-9).then(|| affine::parallelogram_point(O, way, O, -out.signum(), 0.0))
}

/// The point at fraction `t` of `line`.
fn at(line: [[f64; 3]; 2], t: f64) -> [f64; 3] {
    run::cut(line, [0.0; 2], [t, t]).0[0]
}

fn lies_on(body: &Body, face: usize, p: [f64; 3], tol: f64) -> bool {
    body.point_lies_on_face(face, Vec3::from(p), tol).ok().flatten().is_some()
}

/// The least and the greatest corner of the box round `points`.
fn bounds(points: impl Iterator<Item = [f64; 3]>) -> [[f64; 3]; 2] {
    points.fold([[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]], |[lo, hi], p| {
        [std::array::from_fn(|k| lo[k].min(p[k])), std::array::from_fn(|k| hi[k].max(p[k]))]
    })
}

/// Whether two boxes stand farther apart than `reach`.
fn beyond(a: [[f64; 3]; 2], b: [[f64; 3]; 2], reach: f64) -> bool {
    (0..3).any(|k| a[0][k] > b[1][k] + reach || b[0][k] > a[1][k] + reach)
}
