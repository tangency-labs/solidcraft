//! A mitre whose seam ends at a rim that is not square to it: up the corner of a hopper, or of a tray with flared walls
//! (W629). Square to the seam at such an end, one toe of the bead lies past the rim, where there is no skin to read.
//! The section there is the one in the middle of the seam's last straight edge, let out past the rim and cut off along it.

use cad_values::{Plane, Region2, Vec3};
use solidcraft_geom::{PlaneGeom as _, Seg2Geom as _};
use solidcraft_kernel::{Body, behind_planes};

use super::{
    END_IN, MitreRefusal, OBLIQUE, Path, Result, TOUCH, add, arr, cut_edges, dot, dot2, is_straight, mitre_gap, normal, ring, scale, sub, unit,
};

/// How far from the middle of a straight edge its section is read (mm).
const READ: f64 = 2.0 * END_IN;

/// An end of a seam at a leaning rim.
pub(super) struct Rim {
    at: [f64; 3],
    /// The seam's way out there.
    out: [f64; 3],
    /// The normal of the plane both parts end in there, away from the seam.
    normals: Vec<[f64; 3]>,
}

impl Rim {
    /// Where the bead ends at the rim over the skin through `q` with normal `n`: a point there, the way out of the bead
    /// along that skin, square to the rim, and how far the rim runs where the bead reaches `reach` across the seam.
    pub(super) fn over(&self, q: [f64; 3], n: [f64; 3], reach: f64) -> ([f64; 3], [f64; 3], f64) {
        let lean = |m: [f64; 3]| dot(m, self.out);
        let Some(m) = self.normals.iter().copied().min_by(|&x, &y| lean(x).total_cmp(&lean(y))) else { return (q, self.out, reach) };
        let end = sub(self.at, scale(self.out, END_IN));
        let foot = add(q, scale(self.out, dot(sub(end, q), m) / lean(m)));
        (foot, unit(sub(m, scale(n, dot(m, n)))), reach / lean(m))
    }
}

/// A seam as its sections are read, and its ends at leaning rims.
pub(super) struct Drawn {
    pub(super) path: Path,
    rims: [Option<Rim>; 2],
}

impl Drawn {
    /// `seam` of the mitre of face `fa` of `a` and face `fb` of `b`: as it is, but for an end at a leaning rim.
    pub(super) fn of(picks: [(&Body, usize); 2], seam: &Path) -> Self {
        Self::read(picks, seam, false)
    }

    /// [`Drawn::of`], and so too at an outside corner, where each part's skin ends in a plane of its own.
    pub(super) fn at_corners(picks: [(&Body, usize); 2], seam: &Path) -> Self {
        Self::read(picks, seam, true)
    }

    fn read([(a, fa), (b, fb)]: [(&Body, usize); 2], seam: &Path, corners: bool) -> Self {
        let mut drawn = Self { path: seam.clone(), rims: [None, None] };
        let Some(gap) = mitre_gap(a, fa, b, fb) else { return drawn };
        if ring(seam) {
            return drawn;
        }
        // the flat faces beside each cut face, and where its edge with each ends
        let beside = |body: &Body, f: usize| -> Vec<([f64; 3], [[f64; 3]; 2])> {
            let edges = normal(body, f).map(|n| cut_edges(body, f, n)).unwrap_or_default();
            edges.iter().filter_map(|e| Some((normal(body, e.skin)?, [e.pts[0], e.pts[e.pts.len() - 1]]))).collect()
        };
        let (own, other) = (beside(a, fa), beside(b, fb));
        let apart = |p: [f64; 3], q: [f64; 3]| dot(sub(p, q), sub(p, q)).sqrt();
        for k in [0, 1] {
            let run = if k == 0 { seam.first() } else { seam.last() };
            let Some(run) = run.filter(|run| run.len() > 1 && is_straight(run)) else { continue };
            let (first, last) = (run[0], run[run.len() - 1]);
            let (inner, at) = if k == 0 { (last, first) } else { (first, last) };
            let out = unit(sub(at, inner));
            // the plane both parts end in there. (The free edges of two mitred flanges are two planes: the bead ends
            // square between them. A floor the seam stands on faces the bead, a rim away from it)
            let away = |m: [f64; 3]| scale(m, dot(m, out).signum());
            let rim = own.iter().find_map(|&(m, ends)| {
                let m = away(m);
                let q = ends.into_iter().find(|&q| dot(m, out) > OBLIQUE && apart(q, at) <= gap + TOUCH)?;
                let in_it = |p: [f64; 3]| dot(sub(p, q), m).abs() <= TOUCH && apart(p, q) <= 2.0 * gap + TOUCH;
                other.iter().any(|&(o, ends)| dot(away(o), m) > 1.0 - 1e-9 && ends.into_iter().any(in_it)).then_some((m, q))
            });
            let leaning = |m: [f64; 3]| dot(m, out) > OBLIQUE && dot(m, out) < 1.0 - 1e-6;
            // (a plane that takes the skin away beside the seam, not one it runs on past)
            let ended = |body: &Body, cut: usize, skins: &[([f64; 3], [[f64; 3]; 2])]| {
                let n = normal(body, cut)?;
                skins.iter().find_map(|&(m, ends)| {
                    let m = away(m);
                    let q = ends.into_iter().find(|&q| leaning(m) && dot(m, n) < -OBLIQUE && apart(q, at) <= gap + TOUCH)?;
                    Some((m, q))
                })
            };
            let of_both = || {
                let ((m, q), (o, _)) = (ended(a, fa, &own)?, ended(b, fb, &other)?);
                Some((vec![m, o], q))
            };
            let one = rim.filter(|&(m, _)| leaning(m)).map(|(m, q)| (vec![m], q));
            let Some((normals, q)) = one.or_else(|| if corners { of_both() } else { None }) else { continue };
            let m = normals[0];
            // (the seam may end at the other part's corner, a little off that plane)
            let at = add(at, scale(out, dot(sub(q, at), m) / dot(m, out)));
            let read = add(scale(add(inner, at), 0.5), scale(out, READ));
            let end =
                if k == 0 { drawn.path.first_mut().and_then(|run| run.first_mut()) } else { drawn.path.last_mut().and_then(|run| run.last_mut()) };
            if let Some(end) = end {
                *end = read;
                drawn.rims[k] = Some(Rim { at, out, normals });
            }
        }
        drawn
    }

    /// The leaning rim at its start (`k` 0) or its last end.
    pub(super) fn rim(&self, k: usize) -> Option<&Rim> {
        self.rims.get(k)?.as_ref()
    }

    /// Whether it ends at no leaning rim.
    pub(super) fn square(&self) -> bool {
        self.rims.iter().all(Option::is_none)
    }

    /// The end sections of the seam's `sections`, read in the middle of an edge, let out past the leaning rims.
    pub(super) fn let_out(&self, sections: &mut [(Plane, Region2)]) {
        for (k, rim) in self.rims.iter().enumerate() {
            let site = if k == 0 { sections.first_mut() } else { sections.last_mut() };
            let (Some(rim), Some((plane, region))) = (rim, site) else { continue };
            let points = region.outer.segs.iter().flat_map(|seg| (0..=4).map(move |k| seg.point_at(f64::from(k) / 4.0))).map(|v| [v.x, v.y]);
            let wide = points.map(|q: [f64; 2]| dot2(q, q).sqrt()).fold(0.0, f64::max);
            // the farthest any of it has to go to reach the rim's plane, and 1 mm more
            let lean = rim.normals.iter().map(|&m| dot(m, rim.out)).fold(1.0, f64::min);
            let past = wide * (1.0 - lean * lean).max(0.0).sqrt() / lean + 1.0;
            let from = arr(plane.origin);
            plane.origin = add(from, scale(rim.out, dot(sub(rim.at, from), rim.out) + past)).into();
        }
    }

    /// `beads` cut off along the leaning rims, [`END_IN`] off them as at a square end.
    pub(super) fn trimmed(&self, beads: Vec<Body>) -> Result<Vec<Body>> {
        let plane = |rim: &Rim, m: [f64; 3]| Plane::from_normal(Vec3::from(sub(rim.at, scale(rim.out, END_IN))), Vec3::from(m));
        let planes: Vec<Plane> = self.rims.iter().flatten().flat_map(|rim| rim.normals.iter().filter_map(move |&m| plane(rim, m))).collect();
        if planes.is_empty() {
            return Ok(beads);
        }
        beads.iter().map(|bead| behind_planes(bead, &planes)?.0.ok_or(MitreRefusal::NothingLeft)).collect()
    }
}
