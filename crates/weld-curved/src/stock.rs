//! A part's faces as the bead builder reads them: each face's surface and its rim (the edges
//! round it, sampled once), read from the kernel the first time a leg reaches the face.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use cad_geom::about_line::{lean, off_line};
use cad_geom::round_form::RoundForm;
use cad_geom::stock_surf::runs_near;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, EdgeCurve, FaceSurface};

use crate::room::alike;
use crate::surf::Surf;

/// Points read along each rim edge.
const RIM_POINTS: usize = 24;
/// How near (mm) a rim point must come to a section plane to count as on it.
const ON_PLANE: f64 = 1e-9;
/// How near (mm) the plane a crossing is found.
const FOUND: f64 = 1e-12;

/// One edge of a face's rim.
pub(crate) struct Rim {
    pub edge: usize,
    /// The face across the edge; `None` where the edge has no second face.
    pub other: Option<usize>,
    curve: EdgeCurve,
    us: Vec<f64>,
    ps: Vec<Vec3>,
    lo: Vec3,
    hi: Vec3,
}

impl Rim {
    /// A point of the edge near its middle.
    pub(crate) fn middle(&self) -> Option<Vec3> {
        self.ps.get(self.ps.len() / 2).copied()
    }

    /// The points read along the edge.
    pub(crate) fn points(&self) -> &[Vec3] {
        &self.ps
    }

    /// The way the edge runs near `p` (a point of it), from the points read along it.
    pub(crate) fn along(&self, p: Vec3) -> Option<Vec3> {
        runs_near(&self.ps, p)
    }

    /// Whether every point of the edge is further than `reach` from `p` (by its box).
    pub(crate) fn far(&self, p: Vec3, reach: f64) -> bool {
        let gap = |x: f64, lo: f64, hi: f64| (lo - x).max(x - hi).max(0.0);
        let (dx, dy, dz) = (gap(p.x, self.lo.x, self.hi.x), gap(p.y, self.lo.y, self.hi.y), gap(p.z, self.lo.z, self.hi.z));
        dx * dx + dy * dy + dz * dz > reach * reach
    }

    /// Where the edge crosses the plane through `on` square to `t`, added to `out`: where it
    /// passes from one side to the other, and an end of it that lies on the plane with the edge
    /// leaving the plane at once. An edge that lies in the plane (a leg that runs along its
    /// face's rim) crosses nothing.
    pub(crate) fn crossings(&self, on: Vec3, t: Vec3, out: &mut Vec<Vec3>) {
        let g = |p: Vec3| lean(p - on, t);
        let side: Vec<f64> = self.ps.iter().map(|&p| g(p)).collect();
        let on_plane = |i: usize| side.get(i).is_some_and(|x| x.abs() <= ON_PLANE);
        // The last sample off the plane before `i`.
        let mut before: Option<usize> = None;
        let mut i = 0;
        while i < side.len() {
            if on_plane(i) {
                let start = i;
                while i < side.len() && on_plane(i) {
                    i += 1;
                }
                if i - start == 1
                    && (start == 0 || i == side.len())
                    && let Some(&p) = self.ps.get(start)
                {
                    out.push(p);
                }
                continue;
            }
            if let Some(b) = before
                && let (Some(&g0), Some(&g1), Some(&u0), Some(&u1)) = (side.get(b), side.get(i), self.us.get(b), self.us.get(i))
                && (g0 < 0.0) != (g1 < 0.0)
            {
                // Two samples off the plane on either side of it: between them when they are
                // neighbours, else at the middle of the samples on the plane between them.
                let found = if b + 1 == i { self.root(&g, [u0, u1], [g0, g1]) } else { self.ps.get((b + i) / 2).copied() };
                out.extend(found);
            }
            before = Some(i);
            i += 1;
        }
    }

    /// The edge's point between parameters `u` where `g` (of opposite signs `gs` there) is 0:
    /// secant steps kept inside the bracket (the Illinois rule).
    fn root(&self, g: &impl Fn(Vec3) -> f64, [mut a, mut b]: [f64; 2], [mut ga, mut gb]: [f64; 2]) -> Option<Vec3> {
        let mut best = None;
        for _ in 0..60 {
            let mut m = b - gb * (b - a) / (gb - ga);
            if !(m > a.min(b) && m < a.max(b)) {
                m = 0.5 * (a + b);
            }
            let p = self.curve.point(m)?;
            let gm = g(p);
            best = Some(p);
            if gm.abs() <= FOUND || (b - a).abs() <= 1e-15 * (a.abs() + b.abs()).max(1.0) {
                break;
            }
            if (gm < 0.0) != (gb < 0.0) {
                (a, ga) = (b, gb);
            } else {
                ga *= 0.5;
            }
            (b, gb) = (m, gm);
        }
        best
    }
}

/// One face of a part.
pub(crate) struct Face {
    /// `None` for a face with none of [`Surf`]'s forms, or whose material side cannot be read.
    pub surf: Option<Surf>,
    /// The edges round it. Round a ball, cone or ring in several faces (a ball is two or more, split
    /// from pole to pole): the edges round them all, for a leg runs over a split as if it were not there.
    pub rims: Vec<Rim>,
    /// What the kernel said of a leg that starts on a rim edge (by its edge): the side of the
    /// edge the leg set off to, and whether it stayed on the face. One question to an edge: a
    /// leg setting off to the same side later stays or leaves as that one did.
    pub starts: RefCell<HashMap<usize, (bool, bool)>>,
    /// The other part the kernel found just past a sharp rim edge (by its edge, its place in
    /// the joint's others): the next leg over that edge asks by formula first.
    pub beyond: RefCell<HashMap<usize, usize>>,
    /// Whether the face lies to the left of a rim edge (by its edge) as the edge runs, looked at
    /// from outside the part: one question to the kernel for an edge.
    pub left: RefCell<HashMap<usize, bool>>,
}

/// A part, with the faces read so far.
pub(crate) struct Part<'a> {
    pub body: &'a Body,
    faces: RefCell<HashMap<usize, Rc<Face>>>,
}

impl<'a> Part<'a> {
    pub(crate) fn new(body: &'a Body) -> Self {
        Part { body, faces: RefCell::new(HashMap::new()) }
    }

    /// Face `f`, read from the kernel the first time.
    pub(crate) fn face(&self, f: usize) -> Rc<Face> {
        if let Some(face) = self.faces.borrow().get(&f) {
            return face.clone();
        }
        let surf = surface(self.body, f).or_else(|| rounded(self.body, f));
        let mut round_it = rims(self.body, f);
        if let Some(own) = surf.filter(Surf::round) {
            unsplit(self.body, f, &own, &mut round_it);
        }
        let face = Rc::new(Face {
            surf,
            rims: round_it,
            starts: RefCell::default(),
            beyond: RefCell::default(),
            left: RefCell::default(),
        });
        self.faces.borrow_mut().insert(f, face.clone());
        face
    }
}

/// Face `f`'s surface when it is a plane or a cylinder.
pub(crate) fn surface(body: &Body, f: usize) -> Option<Surf> {
    match solidcraft_kernel::face_surface(body, f)? {
        FaceSurface::Plane { normal, point } => Some(Surf::Plane { point, normal: normal.vec() }),
        FaceSurface::Cylinder { origin, axis, radius } => {
            let axis = axis.vec();
            // The cylinder's own normal points away from its axis: the face's side says whether
            // that is out of the material (a tube's outside) or into it (a bore). Where the side
            // cannot be read, the kernel's normal at a point of the face's rim says it.
            let out = match body.face_sense(f) {
                Some(true) => 1.0,
                Some(false) => -1.0,
                None => {
                    let p = rim_point(body, f)?;
                    let n = body.face_normal_at(f, p).ok().flatten()?;
                    if lean(off_line(p, origin, axis), n) >= 0.0 { 1.0 } else { -1.0 }
                }
            };
            Some(Surf::Cylinder { origin, axis, radius, out })
        }
        _ => None,
    }
}

/// Face `f`'s surface when it is a ball's, a cone's or a ring's. Which side its material is on is
/// the kernel's normal at a point of its rim.
fn rounded(body: &Body, f: usize) -> Option<Surf> {
    let form = match solidcraft_kernel::face_surface(body, f)? {
        FaceSurface::Sphere { center, radius } => RoundForm::Sphere { center, radius },
        FaceSurface::Cone { apex, axis, half_angle } => RoundForm::Cone { apex, axis: axis.vec(), half_angle },
        FaceSurface::Torus { center, axis, major, minor } if major > minor => RoundForm::Torus { center, axis: axis.vec(), major, minor },
        _ => return None,
    };
    let p = rim_point(body, f)?;
    let side = lean(form.normal(p)?, body.face_normal_at(f, p).ok().flatten()?);
    (side.abs() > 0.5).then(|| Surf::Round { form, out: side.signum() })
}

/// `round_it`, the edges round face `f` on the surface `own`, made the edges round it and every face
/// that carries it on over the same surface.
fn unsplit(body: &Body, f: usize, own: &Surf, round_it: &mut Vec<Rim>) {
    let mut taken = vec![f];
    let mut k = 0;
    while let Some(other) = round_it.get(k).map(|rim| rim.other) {
        match other {
            Some(g) if taken.contains(&g) => {
                round_it.remove(k);
            }
            Some(g) if rounded(body, g).is_some_and(|other| alike(own, &other)) => {
                taken.push(g);
                round_it.extend(rims(body, g));
            }
            _ => k += 1,
        }
    }
}

/// The middle of the first edge round face `f`.
fn rim_point(body: &Body, f: usize) -> Option<Vec3> {
    let (edge, _) = body.topology().face_edge_loops(f)?.into_iter().flatten().next()?;
    let curve = body.edge_curve(edge as usize)?;
    let [u0, u1] = curve.interval();
    curve.point(0.5 * (u0 + u1))
}

/// The edges round face `f`, each once; a seam (an edge the face uses on both sides) is no rim.
pub(crate) fn rims(body: &Body, f: usize) -> Vec<Rim> {
    let topology = body.topology();
    let mut out: Vec<Rim> = Vec::new();
    for (edge, _) in topology.face_edge_loops(f).unwrap_or_default().into_iter().flatten() {
        let edge = edge as usize;
        if out.iter().any(|r| r.edge == edge) {
            continue;
        }
        let other = match topology.edge_face_pair(edge) {
            Some([a, b]) if a as usize == f && b as usize == f => continue,
            Some([a, b]) => Some(if a as usize == f { b as usize } else { a as usize }),
            None => None,
        };
        let Some(curve) = body.edge_curve(edge) else { continue };
        let [u0, u1] = curve.interval();
        let us: Vec<f64> = (0..=RIM_POINTS).map(|k| u0 + (u1 - u0) * k as f64 / RIM_POINTS as f64).collect();
        let Some(ps) = us.iter().map(|&u| curve.point(u)).collect::<Option<Vec<Vec3>>>() else { continue };
        let Some(&first) = ps.first() else { continue };
        let (lo, hi) = ps.iter().fold((first, first), |(lo, hi), &p| (lo.min(p), hi.max(p)));
        out.push(Rim { edge, other, curve, us, ps, lo, hi });
    }
    out
}
