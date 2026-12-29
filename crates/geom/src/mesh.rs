use crate::prelude::*;
use serde::{Deserialize, Serialize};
use solidcraft_math::det::DetMath;
use solidcraft_values::{Vec3, wire::Arr};

#[cfg(test)]
thread_local! {
    /// The edges [`Mesh::tangent_chain`] looked at to extend a chain, on this thread: the work a
    /// scan of every edge for every edge made quadratic (#3745), counted for the test that checks
    /// it stays linear, whatever else the machine is doing (#9901).
    pub(crate) static CHAIN_CANDIDATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The angle, in radians (2°), a tangent chain continues through: the most two edges at a shared
/// vertex, or the two faces along an edge, may turn from tangent and still be one chain. The one
/// rule for fillet, chamfer, shell and the edge selection that picks a chain, so a near-smooth
/// outline (lines and arcs meeting a degree or so off tangent) chains whole. Drawing and hiding
/// edges is a different question with its own, tighter angle (`smooth_edges::ANGLE`, half a degree).
pub const TANGENT_CHAIN: f64 = 2.0 * std::f64::consts::PI / 180.0;

/// Axis-aligned bounding box.
#[serde_with::serde_as]
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aabb3 {
    #[serde_as(as = "Arr")]
    pub min: Vec3,
    #[serde_as(as = "Arr")]
    pub max: Vec3,
}

impl Default for Aabb3 {
    fn default() -> Self {
        Aabb3::EMPTY
    }
}

impl Aabb3 {
    pub const EMPTY: Aabb3 = Aabb3 {
        min: Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        max: Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };
    pub fn is_empty(&self) -> bool {
        !(self.min.x <= self.max.x && self.min.y <= self.max.y && self.min.z <= self.max.z)
    }
    pub fn add(&mut self, p: Vec3) {
        if p.is_finite() {
            self.min = self.min.min(p);
            self.max = self.max.max(p);
        }
    }
    /// The box holding the images under `f` of its eight corners: for an affine `f` (a move, a
    /// turn, a mirror), the box of the image of every point of this box. Empty for an empty box.
    #[must_use]
    pub fn image_bounds(&self, mut f: impl FnMut(Vec3) -> Vec3) -> Aabb3 {
        let mut out = Aabb3::EMPTY;
        if self.is_empty() {
            return out;
        }
        let (lo, hi) = (self.min, self.max);
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    out.add(f(Vec3::new(x, y, z)));
                }
            }
        }
        out
    }
    pub fn union(&self, o: &Aabb3) -> Aabb3 {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Aabb3 { min: self.min.min(o.min), max: self.max.max(o.max) }
    }
    /// Can points of either box reach farther than `tol` inside the other?
    /// If one interval contains the other, retain the pair. Otherwise the
    /// width of their overlap bounds the depth through the facing ends.
    #[must_use]
    pub fn may_penetrate(&self, other: &Self, tol: f64) -> bool {
        let shallow =
            |lo_a: f64, hi_a: f64, lo_b: f64, hi_b: f64| lo_a <= lo_b && hi_a <= hi_b && solidcraft_math::interval::round_up(hi_a - lo_b) <= tol;
        ![
            (self.min.x, self.max.x, other.min.x, other.max.x),
            (self.min.y, self.max.y, other.min.y, other.max.y),
            (self.min.z, self.max.z, other.min.z, other.max.z),
        ]
        .into_iter()
        .any(|(a0, a1, b0, b1)| shallow(a0, a1, b0, b1) || shallow(b0, b1, a0, a1))
    }
    pub fn center(&self) -> Vec3 {
        if self.is_empty() { Vec3::ZERO } else { (self.min + self.max) * 0.5 }
    }
    pub fn size(&self) -> Vec3 {
        if self.is_empty() { Vec3::ZERO } else { self.max - self.min }
    }
    pub fn diagonal(&self) -> f64 {
        self.size().len()
    }
    /// The point at the given fractions of the way from the least to the greatest corner.
    #[must_use]
    pub fn point_at_fractions(&self, fractions: Vec3) -> Vec3 {
        let between = |low: f64, high: f64, fraction: f64| {
            if low.is_sign_negative() == high.is_sign_negative() {
                low + (high - low) * fraction
            } else {
                // The difference between corners of opposite signs can overflow even inside the box.
                (1.0 - fraction) * low + fraction * high
            }
        };
        Vec3::new(
            between(self.min.x, self.max.x, fractions.x),
            between(self.min.y, self.max.y, fractions.y),
            between(self.min.z, self.max.z, fractions.z),
        )
    }
    /// The sum of the distances of its two corners from the origin, scaled before measuring.
    #[must_use]
    pub fn scaled_corner_lengths(&self, scale: f64) -> f64 {
        let length = |corner: Vec3| {
            let p = corner * scale;
            p.x.det_hypot(p.y).det_hypot(p.z)
        };
        length(self.min) + length(self.max)
    }
    /// Which side of a plane holds this box, given its least and greatest signed heights.
    /// Positive is the normal's side. A crossing or an uncertain side gives `None`.
    /// The ordinary half-space cut counts contact within a billionth of the box scale
    /// as lying on the plane. A caller skipping construction must instead supply the
    /// fitting and model tolerances and clear all three margins strictly.
    #[must_use]
    pub fn half_space_side(&self, [lo, hi]: [f64; 2], clearance: Option<[f64; 2]>) -> Option<bool> {
        if !lo.is_finite() || !hi.is_finite() || lo > hi {
            return None;
        }
        let size = self.diagonal();
        let tol = 1e-9 * (1.0 + size);
        let (above, below) = if let Some([fit, model]) = clearance {
            if ![size, fit, model].into_iter().all(|v| v.is_finite() && v > 0.0) {
                return None;
            }
            let margin = tol.max(fit).max(model);
            (lo > margin, hi < -margin)
        } else {
            (lo >= -tol, hi <= tol)
        };
        match (above, below) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }
    /// Whether a box that [`Aabb3::half_space_side`], without a clearance, takes to lie on one
    /// side of a plane still reaches past it by a slab: `heights` are its eight corners' signed
    /// heights over the plane, corner `k` at the greatest x where bit 0 of `k` is set, y where
    /// bit 1 is and z where bit 2 is, and all four corners of one side of the box lie past the
    /// plane by more than `contact`, the distance at which two faces touch. The billionth of the
    /// box scale is more than that from a size of `1e9 * contact` up. A plane that tilts by
    /// rounding, so that it passes one edge of the side and not the other, or a corner and its
    /// three neighbours, leaves a wedge that thins out to nothing: no slab. A height that is
    /// not finite tells nothing: no slab either.
    #[must_use]
    pub fn half_space_leaves_slab(&self, heights: [f64; 8], contact: f64) -> bool {
        if !contact.is_finite() || contact <= 0.0 || !heights.iter().all(|h| h.is_finite()) {
            return false;
        }
        let ends = heights.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], h| [lo.min(*h), hi.max(*h)]);
        let past = |other: f64| {
            [1, 2, 4].into_iter().any(|bit| {
                [0, bit].into_iter().any(|end| heights.iter().enumerate().filter(|(k, _)| k & bit == end).all(|(_, h)| h * other > contact))
            })
        };
        match self.half_space_side(ends, None) {
            Some(true) => past(-1.0),
            Some(false) => past(1.0),
            None => false,
        }
    }
    /// The box grown by `by` on every side; an empty box stays empty.
    pub fn inflated(&self, by: f64) -> Aabb3 {
        if self.is_empty() {
            return *self;
        }
        let d = Vec3::new(by, by, by);
        Aabb3 { min: self.min - d, max: self.max + d }
    }
    /// Whether `p` lies in the box, its sides included (never in an empty box, never for NaN).
    pub fn contains(&self, p: Vec3) -> bool {
        p.x >= self.min.x && p.y >= self.min.y && p.z >= self.min.z && p.x <= self.max.x && p.y <= self.max.y && p.z <= self.max.z
    }
    /// How far `p` lies from the box: 0 in it or on its sides, infinite from an empty box. Not
    /// meaningful for a point or box that is not finite.
    pub fn distance_to(&self, p: Vec3) -> f64 {
        let d = (self.min - p).max(p - self.max).max(Vec3::ZERO);
        solidcraft_math::det::hypot(solidcraft_math::det::hypot(d.x, d.y), d.z)
    }
    /// The distance between the two boxes' nearest points: 0 when they meet.
    pub fn distance_to_box(&self, o: &Aabb3) -> f64 {
        let d = (self.min - o.max).max(o.min - self.max).max(Vec3::ZERO);
        solidcraft_math::det::hypot(solidcraft_math::det::hypot(d.x, d.y), d.z)
    }
    /// The box both hold: empty when they do not meet.
    pub fn intersection(&self, o: &Aabb3) -> Aabb3 {
        Aabb3 { min: self.min.max(o.min), max: self.max.min(o.max) }
    }
    /// Whether the two boxes share a point (never when either is empty).
    pub fn meets(&self, o: &Aabb3) -> bool {
        self.min.x <= o.max.x
            && o.min.x <= self.max.x
            && self.min.y <= o.max.y
            && o.min.y <= self.max.y
            && self.min.z <= o.max.z
            && o.min.z <= self.max.z
    }
}

/// The box around the finite points (non-finite ones are skipped, as [`Aabb3::add`] does).
impl FromIterator<Vec3> for Aabb3 {
    fn from_iter<I: IntoIterator<Item = Vec3>>(points: I) -> Aabb3 {
        let mut b = Aabb3::EMPTY;
        b.extend(points);
        b
    }
}

impl Extend<Vec3> for Aabb3 {
    fn extend<I: IntoIterator<Item = Vec3>>(&mut self, points: I) {
        for p in points {
            self.add(p);
        }
    }
}

/// The display mesh is solidcraft-values's: one type from the kernel's tessellation to the viewport,
/// with nothing converted on the way. Its geometry here is [`MeshGeom`].
pub use solidcraft_values::{Mesh, MeshBufferLimits};

/// A triangle with its bounding box, as [`find_close_pair`] takes them.
pub type BoxedTriangle = ([Vec3; 3], Aabb3);

/// Most grid cells one triangle is filed under; a larger one is tested against every triangle.
const MAX_CELLS_PER_TRIANGLE: usize = 64;

/// The distance within which an exported mesh's vertices are welded (STL, 3MF and OBJ alike), for
/// a mesh of characteristic size (bounding box diagonal) `size`.
pub fn weld_distance(size: f64) -> f64 {
    (size * 1e-6).max(1e-7)
}

/// Calls `test` on pairs of triangles, one from `a` and one from `b`, whose boxes come within
/// `gap` of each other (each such pair once), until it returns true, and says whether it did.
/// The cost follows the number of close pairs, not `a.len() * b.len()`: `b` is filed in a sparse
/// grid of cells about its typical triangle's size, and each triangle of `a` meets only those in
/// its cells. The work counts against `budget`, one unit each: a grid cell a triangle of `b` is
/// filed under, a cell a triangle of `a` visits, and a call of `test`. `None` when the budget runs out.
pub fn find_close_pair(
    a: &[BoxedTriangle],
    b: &[BoxedTriangle],
    gap: f64,
    budget: &mut usize,
    test: impl FnMut(&BoxedTriangle, &BoxedTriangle) -> bool,
) -> Option<bool> {
    let work = std::cell::Cell::new(*budget);
    let mut test = test;
    let found = find_close_pair_within(a, b, gap, &work, |(_, t), (_, u)| test(t, u));
    *budget = work.get();
    found
}

fn find_close_pair_within(
    a: &[BoxedTriangle],
    b: &[BoxedTriangle],
    gap: f64,
    work: &std::cell::Cell<usize>,
    mut test: impl FnMut((usize, &BoxedTriangle), (usize, &BoxedTriangle)) -> bool,
) -> Option<bool> {
    let spend = |n: usize| -> Option<()> {
        work.set(work.get().checked_sub(n)?);
        Some(())
    };
    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    let close = |x: &Aabb3, y: &Aabb3| {
        x.min.x <= y.max.x + gap
            && y.min.x <= x.max.x + gap
            && x.min.y <= y.max.y + gap
            && y.min.y <= x.max.y + gap
            && x.min.z <= y.max.z + gap
            && y.min.z <= x.max.z + gap
    };
    let mut call = |t: (usize, &BoxedTriangle), u: (usize, &BoxedTriangle)| -> Option<bool> {
        spend(1)?;
        Some(test(t, u))
    };
    let (Some(first), true) = (b.first(), !a.is_empty()) else { return Some(false) };
    // Cell size: the median extent of `b`'s boxes (so most of them span a few cells), at least `gap`.
    let mut extents: Vec<f64> = b
        .iter()
        .map(|(_, bx)| {
            let d = bx.size();
            d.x.max(d.y).max(d.z)
        })
        .filter(|e| e.is_finite())
        .collect();
    let mid = extents.len() / 2;
    let median = if extents.is_empty() { 0.0 } else { *extents.select_nth_unstable_by(mid, f64::total_cmp).1 };
    let origin = first.1.min;
    let cell = median.max(gap).max(1e-9);
    if !(origin.is_finite() && cell.is_finite()) {
        return Some(false);
    }
    let index = |v: f64, o: f64| ((v - o) / cell).floor() as i64;
    let span = |bx: &Aabb3, pad: f64| -> Option<[(i64, i64); 3]> {
        let r = [
            (index(bx.min.x - pad, origin.x), index(bx.max.x + pad, origin.x)),
            (index(bx.min.y - pad, origin.y), index(bx.max.y + pad, origin.y)),
            (index(bx.min.z - pad, origin.z), index(bx.max.z + pad, origin.z)),
        ];
        let count = r.iter().try_fold(1usize, |n, (lo, hi)| n.checked_mul(usize::try_from(hi.checked_sub(*lo)?.checked_add(1)?).ok()?))?;
        (count <= MAX_CELLS_PER_TRIANGLE).then_some(r)
    };
    let mut cells: std::collections::HashMap<(i64, i64, i64), Vec<u32>> = std::collections::HashMap::new();
    let mut big = Vec::new();
    for (j, (_, bx)) in b.iter().enumerate() {
        match span(bx, gap) {
            Some([x, y, z]) => {
                for ix in x.0..=x.1 {
                    for iy in y.0..=y.1 {
                        for iz in z.0..=z.1 {
                            spend(1)?;
                            cells.entry((ix, iy, iz)).or_default().push(j as u32);
                        }
                    }
                }
            }
            None => big.push(j),
        }
    }
    // Per triangle of `b`: the last triangle of `a` tested against it, plus one.
    let mut seen = vec![0usize; b.len()];
    for (i, t) in a.iter().enumerate() {
        for &j in &big {
            if let Some(u) = b.get(j).filter(|u| close(&t.1, &u.1)) {
                seen[j] = i + 1;
                if call((i, t), (j, u))? {
                    return Some(true);
                }
            }
        }
        let Some([x, y, z]) = span(&t.1, 0.0) else {
            // A large triangle of `a`: against all of `b`.
            for (j, u) in b.iter().enumerate() {
                if seen[j] != i + 1 && close(&t.1, &u.1) && call((i, t), (j, u))? {
                    return Some(true);
                }
            }
            continue;
        };
        for ix in x.0..=x.1 {
            for iy in y.0..=y.1 {
                for iz in z.0..=z.1 {
                    spend(1)?;
                    for &j in cells.get(&(ix, iy, iz)).into_iter().flatten() {
                        let (Some(mark), Some(u)) = (seen.get_mut(j as usize), b.get(j as usize)) else { continue };
                        if *mark == i + 1 {
                            continue;
                        }
                        *mark = i + 1;
                        if close(&t.1, &u.1) && call((i, t), (j as usize, u))? {
                            return Some(true);
                        }
                    }
                }
            }
        }
    }
    Some(false)
}

/// Two triangles that pass through each other (see [`Mesh::crosses`]).
/// Where two triangles pass through each other by more than `tol` (see [`Mesh::crosses`]): the
/// middle of the stretch of the line their planes share that both span, or `None`.
fn triangles_cross(t: &[Vec3; 3], u: &[Vec3; 3], tol: f64) -> Option<Vec3> {
    // Signed distances of one triangle's corners from the other's plane, when they lie more
    // than `tol` to both sides of it.
    let sides = |tri: &[Vec3; 3], plane: &[Vec3; 3]| -> Option<(Vec3, [f64; 3])> {
        let n = (plane[1] - plane[0]).cross(plane[2] - plane[0]).normalized()?;
        let d = [n.dot(tri[0] - plane[0]), n.dot(tri[1] - plane[0]), n.dot(tri[2] - plane[0])];
        let (lo, hi) = d.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        (lo < -tol && hi > tol).then_some((n, d))
    };
    let (Some((nu, dt)), Some((nt, du))) = (sides(t, u), sides(u, t)) else { return None };
    let line = nt.cross(nu).normalized()?;
    // Where a triangle's edges pass through the other's plane, measured along the line the
    // two planes share.
    // With the points there, for the middle of the stretch both span.
    let reach = |tri: &[Vec3; 3], d: &[f64; 3]| -> ((f64, Vec3), (f64, Vec3)) {
        let (mut lo, mut hi) = ((f64::INFINITY, Vec3::ZERO), (f64::NEG_INFINITY, Vec3::ZERO));
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let (p, q, dp, dq) = (tri[i], tri[j], d[i], d[j]);
            if (dp < 0.0) != (dq < 0.0) && dp != dq {
                let x = p + (q - p) * (dp / (dp - dq));
                let at = line.dot(x);
                if at < lo.0 {
                    lo = (at, x);
                }
                if at > hi.0 {
                    hi = (at, x);
                }
            }
        }
        (lo, hi)
    };
    let ((t0, t1), (u0, u1)) = (reach(t, &dt), reach(u, &du));
    let (from, to) = (if t0.0 > u0.0 { t0 } else { u0 }, if t1.0 < u1.0 { t1 } else { u1 });
    (to.0 - from.0 > tol).then(|| (from.1 + to.1) * 0.5)
}

/// Mass properties of a closed mesh.
#[serde_with::serde_as]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MeshMeasure {
    pub volume: f64,
    pub area: f64,
    #[serde_as(as = "Arr")]
    pub centroid: Vec3,
}

/// Volume, centroid and inertia tensor of a closed mesh at unit density: the inertia is about
/// the centroid, in the mesh's axes (times a density, mass and inertia in that density's units).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MassProperties {
    pub volume: f64,
    pub centroid: Vec3,
    pub inertia: [[f64; 3]; 3],
}

/// The geometry of a display mesh ([`Mesh`]): its measures, point and ray
/// queries, and the edge chains and face patches picking extends to. In scope with
/// `use solidcraft_geom::prelude::*`.
pub trait MeshGeom {
    /// Generate angle-weighted corner normals without changing positions or connectivity.
    /// Only opposite, two-face manifold edges join a smoothing fan. A group of zero
    /// stays flat; different groups, boundaries and creases never share a normal.
    /// Degenerate faces do not join or weight a fan; their corner metadata uses
    /// a unit fallback so mesh-body validation can discard repeated-index faces.
    /// `groups == None` is an explicitly requested crease policy for unannotated meshes.
    fn crease_corner_normals(&self, angle: f64, groups: Option<&[u32]>) -> Result<Vec<[Vec3; 3]>, String>;
    /// [`MassProperties`] of a closed mesh, by the divergence theorem over the tetrahedra its
    /// triangles make with one mesh vertex. `None` unless every edge (by vertex index: weld first) is
    /// shared by exactly two triangles that cross it in opposite directions (closed, consistently
    /// oriented), or for a mesh without volume or with non-finite values.
    fn mass_properties(&self) -> Option<MassProperties>;

    /// Pieces of one surface joined across hidden seams, including `face` itself.
    fn surface_patch(&self, face: usize) -> Vec<usize>;

    /// The seams' face links, read once over every edge, for [`MeshGeom::surface_patch`] of many
    /// faces: asked one face at a time, each read every edge again (#34268).
    fn surface_patches(&self) -> SurfacePatches;

    /// A complete circular rim may be split into several kernel edges. Keep its pieces
    /// together for picking, without joining other tangent curves or changing edge indices.
    fn circular_rim(&self, edge: usize) -> Vec<usize>;

    /// The edges reached from `e` through vertices where the next edge continues smoothly
    /// (angle between the end tangents below `max_angle`), including `e` itself.
    fn tangent_chain(&self, e: usize, max_angle: f64) -> Vec<usize>;

    /// Whether the two faces at edge `i` meet tangentially (within `max_angle` radians) there: the
    /// join [`MeshGeom::tangent_chain`] passes through. A crease the model protects is never one.
    fn tangent_join(&self, i: usize, max_angle: f64) -> bool;

    fn bounds(&self) -> Aabb3;

    /// Signed volume (divergence theorem), surface area and volume centroid.
    fn measure(&self) -> MeshMeasure;

    /// Append another mesh (face ids offset by `face_offset`).
    fn append(&mut self, o: &Mesh, face_offset: u32);

    /// Number of triangles a ray crosses (for inside/outside tests on closed meshes), each
    /// crossing counted once ([`ray_crosses`]).
    fn ray_crossings(&self, o: Vec3, dir: Vec3) -> usize;

    /// Point inside a closed mesh (majority vote of three skewed rays).
    fn contains(&self, p: Vec3) -> bool;

    /// Whether the surfaces of two meshes pass through each other by more than `tol`: some
    /// triangle of one has corners more than `tol` to both sides of a triangle of the other,
    /// and the reverse, and they share a stretch of the line where their planes meet longer
    /// than `tol`. Faces that only touch, lie on each other or stop on the other surface don't
    /// count, nor do two facetings of one curved surface that are within `tol` of it. Bodies
    /// can still overlap without crossing: one inside the other, or sharing a slab between
    /// faces that are parallel or in one plane.
    fn crosses(&self, o: &Mesh, tol: f64) -> bool;

    /// [`Mesh::crosses`], leaving out the crossings for which `ignored` holds, asked with the
    /// middle of the stretch the two triangles share and the faces of this mesh's and `o`'s
    /// triangle (`u32::MAX` where a mesh has no face for it): where both meshes stand for one
    /// surface of both bodies, and their facets cross by the facetings' error alone.
    fn crosses_except(&self, o: &Mesh, tol: f64, ignored: impl Fn(Vec3, u32, u32) -> bool) -> bool;

    /// Closest intersection of a ray with the mesh: (distance along `dir`, triangle index).
    ///
    /// Watertight (Woop, Benthin & Wald, "Watertight Ray/Triangle Intersection", JCGT 2(1),
    /// 2013): the vertices are moved into a frame where the ray runs along +z through the
    /// origin, and each edge's side test is computed from those per-vertex values alone, so the
    /// two triangles that share an edge get exactly opposite values there. A ray through a
    /// shared edge or vertex hits at least one of them; it never slips between them.
    fn raycast(&self, o: Vec3, dir: Vec3) -> Option<(f64, usize)>;

    /// An index for many `contains` queries on this mesh.
    fn inside_index(&self) -> InsideIndex<'_>;
}

impl MeshGeom for Mesh {
    /// Generate angle-weighted corner normals without changing positions or connectivity.
    /// Only opposite, two-face manifold edges join a smoothing fan. A group of zero
    /// stays flat; different groups, boundaries and creases never share a normal.
    /// Degenerate faces do not join or weight a fan; their corner metadata uses
    /// a unit fallback so mesh-body validation can discard repeated-index faces.
    /// `groups == None` is an explicitly requested crease policy for unannotated meshes.
    fn crease_corner_normals(&self, angle: f64, groups: Option<&[u32]>) -> Result<Vec<[Vec3; 3]>, String> {
        if !angle.is_finite() || !(0.0..=std::f64::consts::PI).contains(&angle) || groups.is_some_and(|g| g.len() != self.triangles.len()) {
            return Err("invalid mesh smoothing angle or group count".into());
        }
        let corners = self.triangles.len().checked_mul(3).ok_or("mesh smoothing size overflow")?;
        let mut parent = Vec::new();
        parent.try_reserve_exact(corners).map_err(|_| "could not reserve mesh smoothing fans")?;
        parent.extend(0..corners);
        let mut weld = std::collections::HashMap::new();
        weld.try_reserve(self.positions.len()).map_err(|_| "could not reserve mesh smoothing vertices")?;
        let mut canonical = Vec::new();
        canonical.try_reserve_exact(self.positions.len()).map_err(|_| "could not reserve mesh smoothing vertex indices")?;
        for p in &self.positions {
            if !p.is_finite() {
                return Err("non-finite mesh smoothing position".into());
            }
            let next = weld.len();
            canonical.push(*weld.entry([(p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits()]).or_insert(next));
        }
        let mut normals = Vec::new();
        normals.try_reserve_exact(self.triangles.len()).map_err(|_| "could not reserve mesh smoothing normals")?;
        // A third incident face makes an edge non-manifold and prevents a join.
        let mut edges = std::collections::HashMap::<(usize, usize), (usize, Option<usize>, usize)>::new();
        edges.try_reserve(corners).map_err(|_| "could not reserve mesh smoothing edges")?;
        for (i, t) in self.triangles.iter().enumerate() {
            let [a, b, c] = t.map(|v| self.positions.get(v as usize).copied());
            let (Some(a), Some(b), Some(c)) = (a, b, c) else { return Err("mesh smoothing index is missing".into()) };
            let n = (b - a)
                .cross(c - a)
                .normalized()
                .filter(|n| n.is_finite() && [b - a, c - b, a - c].iter().all(|edge| edge.normalized().is_some_and(|v| v.is_finite())));
            let Some(n) = n else {
                // An unusable face must not turn its neighbours' shared edge into
                // a non-manifold edge or contribute a fabricated fan direction.
                normals.push(Vec3::ZERO);
                continue;
            };
            normals.push(n);
            for k in 0..3 {
                let (a, b) = (canonical[t[k] as usize], canonical[t[(k + 1) % 3] as usize]);
                edges
                    .entry((a.min(b), a.max(b)))
                    .and_modify(|e| {
                        e.1 = Some(i * 3 + k);
                        e.2 += 1;
                    })
                    .or_insert((i * 3 + k, None, 1));
            }
        }
        fn root(parent: &mut [usize], mut k: usize) -> usize {
            while parent[k] != k {
                parent[k] = parent[parent[k]];
                k = parent[k];
            }
            k
        }
        let cosine = angle.det_cos();
        for (_, (first, second, count)) in edges {
            let Some(second) = second.filter(|_| count == 2) else { continue };
            let (a, b) = (first / 3, second / 3);
            if normals[a].dot(normals[b]) < cosine || groups.is_some_and(|g| g[a] == 0 || g[a] != g[b]) {
                continue;
            }
            let (ak, bk) = (first % 3, second % 3);
            // Consistent winding is required; do not smooth across an ambiguous join.
            if canonical[self.triangles[a][ak] as usize] != canonical[self.triangles[b][(bk + 1) % 3] as usize]
                || canonical[self.triangles[a][(ak + 1) % 3] as usize] != canonical[self.triangles[b][bk] as usize]
            {
                continue;
            }
            for (x, y) in [(first, b * 3 + (bk + 1) % 3), (a * 3 + (ak + 1) % 3, second)] {
                let (x, y) = (root(&mut parent, x), root(&mut parent, y));
                parent[y] = x;
            }
        }
        let mut sums = Vec::new();
        sums.try_reserve_exact(corners).map_err(|_| "could not reserve mesh smoothing sums")?;
        sums.resize(corners, Vec3::ZERO);
        for (i, t) in self.triangles.iter().enumerate() {
            if normals[i] == Vec3::ZERO {
                continue;
            }
            for k in 0..3 {
                let p = self.positions[t[k] as usize];
                let a = (self.positions[t[(k + 1) % 3] as usize] - p).normalized().ok_or("degenerate smoothing corner")?;
                let b = (self.positions[t[(k + 2) % 3] as usize] - p).normalized().ok_or("degenerate smoothing corner")?;
                let weight = a.dot(b).clamp(-1.0, 1.0).det_acos();
                let r = root(&mut parent, i * 3 + k);
                sums[r] += normals[i] * weight;
            }
        }
        let mut out = Vec::new();
        out.try_reserve_exact(self.triangles.len()).map_err(|_| "could not reserve mesh shading result")?;
        for (i, n) in normals.into_iter().enumerate() {
            if n == Vec3::ZERO {
                out.push([Vec3::Z; 3]);
                continue;
            }
            out.push(std::array::from_fn(|k| {
                let r = root(&mut parent, i * 3 + k);
                sums[r].normalized().filter(|v| v.dot(n) > 0.0).unwrap_or(n)
            }));
        }
        Ok(out)
    }

    fn mass_properties(&self) -> Option<MassProperties> {
        // Closed and consistently oriented: each edge is crossed once in each direction.
        let mut edges: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
        for t in &self.triangles {
            for edge in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if !edges.insert(edge) {
                    return None;
                }
            }
        }
        if edges.is_empty() || edges.iter().any(|&(a, b)| !edges.contains(&(b, a))) {
            return None;
        }
        // Measured from one mesh vertex, so the tetrahedra and the parallel-axis correction stay
        // on the scale of the part however far it lies from the coordinate origin.
        let origin = *self.positions.get(*self.triangles.first()?.first()? as usize)?;
        let xyz = |v: Vec3| [v.x, v.y, v.z];
        let (mut v6, mut first, mut second) = (0.0, Vec3::ZERO, [[0.0f64; 3]; 3]);
        for t in &self.triangles {
            let [a, b, c] = self.tri(t)?.map(|p| p - origin);
            let det = a.dot(b.cross(c));
            v6 += det;
            first += (a + b + c) * det;
            // ∫ x xᵀ over the tetrahedron (0, a, b, c) = det/120 · (Σ p pᵀ + s sᵀ), s = a + b + c.
            let (p, s) = ([xyz(a), xyz(b), xyz(c)], xyz(a + b + c));
            for (i, row) in second.iter_mut().enumerate() {
                for (j, cell) in row.iter_mut().enumerate() {
                    *cell += det / 120.0 * (p.iter().map(|q| q[i] * q[j]).sum::<f64>() + s[i] * s[j]);
                }
            }
        }
        if !(v6.abs() / 6.0 > 1e-12) {
            return None;
        }
        // Inward-facing: every sum changes sign together.
        let sign = v6.signum();
        let volume = v6.abs() / 6.0;
        let local = first / (4.0 * v6);
        let c = xyz(local);
        let mut about = [[0.0f64; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                about[i][j] = sign * second[i][j] - volume * c[i] * c[j];
            }
        }
        let trace = about[0][0] + about[1][1] + about[2][2];
        let mut inertia = [[0.0f64; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                inertia[i][j] = if i == j { trace } else { 0.0 } - about[i][j];
            }
        }
        let centroid = origin + local;
        let finite = volume.is_finite() && centroid.is_finite() && inertia.iter().flatten().all(|x| x.is_finite());
        finite.then_some(MassProperties { volume, centroid, inertia })
    }

    fn surface_patch(&self, face: usize) -> Vec<usize> {
        self.surface_patches().patch(face)
    }

    fn surface_patches(&self) -> SurfacePatches {
        if self.seams.is_empty() || self.edge_faces.is_empty() {
            return SurfacePatches::default();
        }
        SurfacePatches { adj: seam_face_adj(self) }
    }

    fn circular_rim(&self, edge: usize) -> Vec<usize> {
        let single = vec![edge];
        let Some(p) = self.edges.get(edge).filter(|p| p.len() >= 3) else { return single };
        let (Some(&a), Some(&b), Some(&c)) = (p.first(), p.get(p.len() / 2), p.last()) else { return single };
        let (u, v) = (b - a, c - a);
        let n = u.cross(v);
        if !(n.len2() > u.len2() * v.len2() * 1e-12) {
            return single;
        }
        let center = a + (v.cross(n) * u.len2() + n.cross(u) * v.len2()) / (2.0 * n.len2());
        let radius = center.dist(a);
        let normal = n.normalized().unwrap_or(Vec3::ZERO);
        let tol = (radius * 1e-6).max(1e-9);
        let mut rim = self.tangent_chain(edge, TANGENT_CHAIN);
        if rim.len() < 2 || !radius.is_finite() {
            return single;
        }
        // The two surfaces an edge separates, seam-split pieces counted as one surface.
        // Seam-connected patches partition faces into disjoint components, so two faces belong to
        // the same patch iff their component's canonical representative (minimum face id) matches.
        let mut seam_adj: Option<std::collections::HashMap<usize, Vec<usize>>> = None;
        let mut patch_rep: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        let mut sides = |i: usize| -> Option<Vec<usize>> {
            let fs = self.edge_faces.get(i)?;
            let mut s: Vec<usize> = if self.seams.is_empty() {
                fs.iter().map(|&f| f as usize).collect()
            } else {
                let adj = seam_adj.get_or_insert_with(|| seam_face_adj(self));
                fs.iter()
                    .map(|&f| {
                        let f = f as usize;
                        if let Some(&rep) = patch_rep.get(&f) {
                            return rep;
                        }
                        if !adj.contains_key(&f) {
                            return f;
                        }
                        let patch = surface_patch_from_adj(adj, f);
                        let rep = patch.first().copied().unwrap_or(f);
                        for member in patch {
                            patch_rep.insert(member, rep);
                        }
                        rep
                    })
                    .collect()
            };
            s.sort_unstable();
            Some(s)
        };
        let first = sides(edge);
        // All samples must lie on this circle, every end must join exactly one other piece,
        // and every piece must separate the same two surfaces. Open arcs, ellipses, branching
        // tangent chains, and a circle shared by two different face pairs stay separate.
        let mut rim_ends: Vec<(usize, Vec3)> = Vec::with_capacity(rim.len().saturating_mul(2));
        for &i in &rim {
            if sides(i) != first {
                return single;
            }
            let Some(points) = self.edges.get(i) else { return single };
            if points.iter().any(|q| !q.is_finite() || (q.dist(center) - radius).abs() > tol || (*q - center).dot(normal).abs() > tol) {
                return single;
            }
            for end in [points.first(), points.last()].into_iter().flatten() {
                rim_ends.push((i, *end));
            }
        }
        let mut grid = EndpointGrid::try_new(tol, rim.len());
        if let Some(g) = &mut grid {
            for &(i, end) in &rim_ends {
                if !g.insert(end, (i, end)) {
                    grid = None;
                    break;
                }
            }
        }
        for &(i, end) in &rim_ends {
            let mut joins = 0usize;
            let queried = grid.as_ref().is_some_and(|g| {
                g.for_each_near(end, |&(j, q)| {
                    if j != i && q.dist(end) < tol {
                        joins += 1;
                    }
                })
            });
            if !queried {
                joins = rim_ends.iter().filter(|&&(j, q)| j != i && q.dist(end) < tol).count();
            }
            if joins != 1 {
                return single;
            }
        }
        rim.sort_unstable();
        rim
    }
    /// Whether the two faces at edge `i` meet tangentially (within `max_angle` radians) there: the
    /// join [`MeshGeom::tangent_chain`] passes through. A crease the model protects is never one.
    fn tangent_join(&self, i: usize, max_angle: f64) -> bool {
        smooth_seam(self, i, max_angle.det_cos(), None)
    }

    fn tangent_chain(&self, e: usize, max_angle: f64) -> Vec<usize> {
        // (end point, direction leaving the edge there). A polyline's end chord leans inward
        // on a curve by half the turn to the next chord; extrapolating the two end chords
        // recovers the curve's end tangent.
        let end_dir = |p0: Vec3, p1: Vec3, p2: Option<Vec3>| -> Option<Vec3> {
            let u1 = (p0 - p1).normalized()?;
            match p2.and_then(|p2| (p1 - p2).normalized()) {
                Some(u2) => (u1 * 1.5 - u2 * 0.5).normalized(),
                None => Some(u1),
            }
        };
        let ends = |i: usize| -> Option<[(Vec3, Vec3); 2]> {
            let p = self.edges.get(i)?;
            let n = p.len();
            let (a, a1, a2) = (*p.first()?, *p.get(1)?, p.get(2).copied().filter(|_| n > 2));
            let (b, b1) = (*p.last()?, *p.get(n.checked_sub(2)?)?);
            let b2 = n.checked_sub(3).and_then(|k| p.get(k)).copied();
            Some([(a, end_dir(a, a1, a2)?), (b, end_dir(b, b1, b2)?)])
        };
        let size = self.bounds().diagonal().max(1e-9);
        let tol = size * 1e-7;
        let cos = max_angle.det_cos();
        let mut chain = vec![e];
        let mut face_tris: Option<FaceTriIndex> = None;
        if smooth_seam(self, e, cos, Some(&mut face_tris)) {
            return chain;
        }
        // The edges by the grid cell of each end, so each step looks only at the edges that end
        // near it (#3745: scanning every edge for every edge of a long helical chain held a hover
        // for seconds). Cells are twice the join tolerance: two ends within it share a cell or
        // touch neighbouring ones.
        let mut at_end = EndpointGrid::try_new(tol, self.edges.len());
        if let Some(grid) = &mut at_end {
            'index: for (i, p) in self.edges.iter().enumerate() {
                for q in [p.first(), p.last()].into_iter().flatten().filter(|q| q.is_finite()) {
                    if !grid.insert_dedup(*q, i) {
                        at_end = None;
                        break 'index;
                    }
                }
            }
        }
        let mut in_chain: std::collections::HashSet<usize> = chain.iter().copied().collect();
        let mut seam_cache: Vec<Option<bool>> = vec![None; self.edges.len()];
        let mut todo = vec![e];
        while let Some(cur) = todo.pop() {
            let Some(ce) = ends(cur) else { continue };
            // The edges with an end near one of `cur`'s, in edge order (as a scan of every edge
            // meets them).
            let mut near: Vec<usize> = Vec::new();
            let indexed = at_end.as_ref().is_some_and(|grid| ce.iter().all(|(p, _)| grid.for_each_near(*p, |&i| near.push(i))));
            if indexed {
                near.sort_unstable();
                near.dedup();
            } else {
                near.clear();
                near.extend(0..self.edges.len());
            }
            for i in near {
                #[cfg(test)]
                CHAIN_CANDIDATES.with(|n| n.set(n.get() + 1));
                if in_chain.contains(&i) || !self.edge_pickable(i) {
                    continue;
                }
                let is_smooth_seam = seam_cache.get(i).copied().flatten().unwrap_or_else(|| {
                    let v = smooth_seam(self, i, cos, Some(&mut face_tris));
                    if let Some(slot) = seam_cache.get_mut(i) {
                        *slot = Some(v);
                    }
                    v
                });
                if is_smooth_seam {
                    continue;
                }
                let Some(ne) = ends(i) else { continue };
                // Smooth: leaving `cur` at a shared end continues into `i` (opposite directions).
                let smooth = ce.iter().any(|(p, d)| ne.iter().any(|(q, dn)| p.dist(*q) < tol && d.dot(-*dn) > cos));
                if smooth && chain.len() < 10_000 {
                    chain.push(i);
                    in_chain.insert(i);
                    todo.push(i);
                }
            }
        }
        chain
    }

    fn bounds(&self) -> Aabb3 {
        let mut b = Aabb3::EMPTY;
        for p in &self.positions {
            b.add(*p);
        }
        b
    }

    fn measure(&self) -> MeshMeasure {
        let (mut v6, mut area, mut c) = (0.0, 0.0, Vec3::ZERO);
        for t in &self.triangles {
            let Some([a, b, cc]) = self.tri(t) else { continue };
            let d = a.dot(b.cross(cc));
            v6 += d;
            c += (a + b + cc) * d;
            area += (b - a).cross(cc - a).len() * 0.5;
        }
        // A closed mesh's volume and centre come from a point on it, so they don't lose to
        // rounding far from the origin. An open mesh's volume depends on the point it is measured
        // from, so it keeps the coordinate origin: one that measures inside out from there still
        // does, and its mass stays unknown.
        if let Some((volume, centroid)) = solidcraft_math::mass::closed_surface_volume(&self.positions, self.triangle_indices()) {
            let centroid = centroid.map_or_else(|| self.bounds().center(), Vec3::from);
            return MeshMeasure { volume, area, centroid };
        }
        let volume = v6 / 6.0;
        let centroid = if v6.abs() > 1e-12 { c / (4.0 * v6) } else { self.bounds().center() };
        MeshMeasure { volume, area, centroid }
    }

    fn append(&mut self, o: &Mesh, face_offset: u32) {
        let base = u32::try_from(self.positions.len()).unwrap_or(u32::MAX);
        self.positions.extend_from_slice(&o.positions);
        self.normals.extend_from_slice(&o.normals);
        self.triangles.extend(o.triangles.iter().map(|t| [t[0].saturating_add(base), t[1].saturating_add(base), t[2].saturating_add(base)]));
        self.tri_face.extend(o.tri_face.iter().map(|f| f.saturating_add(face_offset)));
        self.edges.extend(o.edges.iter().cloned());
    }

    fn ray_crossings(&self, o: Vec3, dir: Vec3) -> usize {
        self.triangles.iter().filter_map(|t| self.tri(t)).filter(|&[a, b, c]| ray_crosses(a, b, c, o, dir)).count()
    }

    fn contains(&self, p: Vec3) -> bool {
        let dirs = [Vec3::new(0.5773, 0.5774, 0.5776), Vec3::new(-0.6123, 0.3141, 0.7254), Vec3::new(0.2718, -0.8414, 0.4673)];
        dirs.iter().filter(|d| self.ray_crossings(p, **d) % 2 == 1).count() >= 2
    }

    fn crosses(&self, o: &Mesh, tol: f64) -> bool {
        self.crosses_except(o, tol, |_, _, _| false)
    }

    fn crosses_except(&self, o: &Mesh, tol: f64, ignored: impl Fn(Vec3, u32, u32) -> bool) -> bool {
        if !tol.is_finite() {
            return false;
        }
        let tol = tol.max(0.0);
        let (ba, bb) = (self.bounds(), o.bounds());
        let region = Aabb3 { min: ba.min.max(bb.min), max: ba.max.min(bb.max) };
        if region.is_empty() {
            return false;
        }
        // The triangles near the other mesh, with their faces.
        let near = |m: &Mesh| -> (Vec<BoxedTriangle>, Vec<u32>) {
            m.triangles
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let t = m.tri(t)?;
                    let mut bx = Aabb3::EMPTY;
                    t.iter().for_each(|p| bx.add(*p));
                    (!bx.is_empty() && bx.meets(&region)).then(|| ((t, bx), m.tri_face.get(i).copied().unwrap_or(u32::MAX)))
                })
                .unzip()
        };
        let ((ta, fa), (tb, fb)) = (near(self), near(o));
        if ta.is_empty() || tb.is_empty() {
            return false;
        }
        let work = std::cell::Cell::new(usize::MAX);
        let face = |faces: &[u32], i: usize| faces.get(i).copied().unwrap_or(u32::MAX);
        find_close_pair_within(&ta, &tb, 0.0, &work, |(i, (t, _)), (j, (u, _))| {
            triangles_cross(t, u, tol).is_some_and(|at| !ignored(at, face(&fa, i), face(&fb, j)))
        })
        .unwrap_or(false)
    }

    fn raycast(&self, o: Vec3, dir: Vec3) -> Option<(f64, usize)> {
        let frame = RayFrame::new(o, dir)?;
        frame.nearest(self.triangle_indices().iter().map(|t| self.tri(t)))
    }

    fn inside_index(&self) -> InsideIndex<'_> {
        InsideIndex::new(self)
    }
}

/// A mesh's faces linked across its hidden seams ([`MeshGeom::surface_patches`]).
#[derive(Clone, Debug, Default)]
pub struct SurfacePatches {
    adj: std::collections::HashMap<usize, Vec<usize>>,
}

impl SurfacePatches {
    /// [`MeshGeom::surface_patch`] of `face`.
    pub fn patch(&self, face: usize) -> Vec<usize> {
        surface_patch_from_adj(&self.adj, face)
    }
}

/// Face-to-face adjacency across hidden (non-sharp) seam edges.
///
/// Connecting each qualifying seam's first face to every other face on that edge induces the same
/// connected components as linking every pair, in `O(sum |edge_faces|)` time and space.
fn seam_face_adj(mesh: &Mesh) -> std::collections::HashMap<usize, Vec<usize>> {
    let mut adj: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for (ei, (fs, &is_seam)) in mesh.edge_faces.iter().zip(&mesh.seams).enumerate() {
        if !is_seam || mesh.sharp_edges.get(ei).copied().unwrap_or(false) {
            continue;
        }
        let Some((&first, rest)) = fs.split_first() else { continue };
        let first = first as usize;
        for &other in rest {
            let other = other as usize;
            if other != first {
                adj.entry(first).or_default().push(other);
                adj.entry(other).or_default().push(first);
            }
        }
    }
    adj
}

fn surface_patch_from_adj(adj: &std::collections::HashMap<usize, Vec<usize>>, face: usize) -> Vec<usize> {
    if !adj.contains_key(&face) {
        return vec![face];
    }
    let mut patch = vec![face];
    let mut seen = std::collections::HashSet::from([face]);
    let mut todo = vec![face];
    while let Some(f) = todo.pop() {
        if let Some(neighbors) = adj.get(&f) {
            for &next in neighbors {
                if seen.insert(next) {
                    patch.push(next);
                    todo.push(next);
                }
            }
        }
    }
    patch.sort_unstable();
    patch
}

/// 3D spatial hash grid with cell width `2 * tol`, so any two points within `tol` share a cell or
/// lie in adjacent cells of the 3×3×3 neighborhood. Returns `None` / `false` when `tol` or a
/// coordinate cannot be quantized safely (`!(tol > 0.0 && tol.is_finite())`, non-finite point, or
/// `|coord| >= 1e11 * tol`), allowing callers to fall back to an exact linear scan.
struct EndpointGrid<T> {
    cell: f64,
    max_coord: f64,
    cells: std::collections::HashMap<[i64; 3], Vec<T>>,
}

impl<T> EndpointGrid<T> {
    fn try_new(tol: f64, capacity: usize) -> Option<Self> {
        let cell = tol * 2.0;
        if !(tol > 0.0 && tol.is_finite() && cell > 0.0 && cell.is_finite()) {
            return None;
        }
        Some(Self { cell, max_coord: 1e11 * tol, cells: std::collections::HashMap::with_capacity(capacity) })
    }

    fn key(&self, p: Vec3) -> Option<[i64; 3]> {
        if !p.is_finite() || p.x.abs() >= self.max_coord || p.y.abs() >= self.max_coord || p.z.abs() >= self.max_coord {
            return None;
        }
        let (gx, gy, gz) = ((p.x / self.cell).floor(), (p.y / self.cell).floor(), (p.z / self.cell).floor());
        if !(gx.is_finite() && gy.is_finite() && gz.is_finite()) {
            return None;
        }
        Some([gx as i64, gy as i64, gz as i64])
    }

    fn insert(&mut self, p: Vec3, value: T) -> bool {
        let Some(k) = self.key(p) else { return false };
        self.cells.entry(k).or_default().push(value);
        true
    }

    fn insert_dedup(&mut self, p: Vec3, value: T) -> bool
    where
        T: PartialEq,
    {
        let Some(k) = self.key(p) else { return false };
        let slot = self.cells.entry(k).or_default();
        if slot.last() != Some(&value) {
            slot.push(value);
        }
        true
    }

    fn for_each_near(&self, p: Vec3, mut f: impl FnMut(&T)) -> bool {
        let Some([x, y, z]) = self.key(p) else { return false };
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = self.cells.get(&[x + dx, y + dy, z + dz]) {
                        for item in bucket {
                            f(item);
                        }
                    }
                }
            }
        }
        true
    }
}

/// Per-face triangle index built lazily on the first unflagged `smooth_seam` fallback in
/// [`MeshGeom::tangent_chain`]. Preserves ascending triangle index order so closest-vertex
/// tie-breaking matches a linear scan of the mesh triangles.
enum FaceTriIndex {
    Dense { offsets: Vec<usize>, tri_ids: Vec<usize> },
    Sparse(std::collections::HashMap<u32, Vec<usize>>),
}

impl FaceTriIndex {
    fn build(tri_face: &[u32]) -> Self {
        let count = tri_face.len();
        let Some(max_face) = tri_face.iter().copied().max() else {
            return Self::Dense { offsets: Vec::new(), tri_ids: Vec::new() };
        };
        let dense_limit = count.saturating_mul(4).clamp(1024, 1 << 20);
        if let Ok(max_face) = usize::try_from(max_face)
            && max_face < dense_limit
        {
            let num_faces = max_face + 1;
            let mut offsets = vec![0usize; num_faces + 1];
            for &f in tri_face {
                offsets[f as usize + 1] += 1;
            }
            for i in 1..offsets.len() {
                offsets[i] += offsets[i - 1];
            }
            let mut write = offsets[..num_faces].to_vec();
            let mut tri_ids = vec![0usize; count];
            for (ti, &f) in tri_face.iter().enumerate() {
                let slot = &mut write[f as usize];
                tri_ids[*slot] = ti;
                *slot += 1;
            }
            Self::Dense { offsets, tri_ids }
        } else {
            let mut map: std::collections::HashMap<u32, Vec<usize>> = std::collections::HashMap::new();
            for (ti, &f) in tri_face.iter().enumerate() {
                map.entry(f).or_default().push(ti);
            }
            Self::Sparse(map)
        }
    }

    fn for_face(&self, face: u32) -> &[usize] {
        match self {
            Self::Dense { offsets, tri_ids } => {
                let Ok(f) = usize::try_from(face) else { return &[] };
                let (Some(&start), Some(&end)) = (offsets.get(f), f.checked_add(1).and_then(|next| offsets.get(next))) else {
                    return &[];
                };
                tri_ids.get(start..end).unwrap_or(&[])
            }
            Self::Sparse(map) => map.get(&face).map(Vec::as_slice).unwrap_or(&[]),
        }
    }
}

/// Whether the two faces at edge `i` meet tangentially there (a smooth seam, with no corner).
fn smooth_seam(mesh: &Mesh, i: usize, cos: f64, face_tris: Option<&mut Option<FaceTriIndex>>) -> bool {
    if mesh.sharp_edges.get(i).copied().unwrap_or(false) {
        return false;
    }
    if mesh.smooth_edges.get(i).copied().unwrap_or(false) {
        return true;
    }
    let Some([a, b]) = mesh.edge_faces.get(i).map(Vec::as_slice) else { return false };
    if a == b {
        return false;
    }
    let Some(p) = mesh.edges.get(i) else { return false };
    let (Some(&first), Some(&mid)) = (p.first(), p.get(p.len() / 2)) else { return false };
    let index = face_tris.map(|slot| {
        let idx: &FaceTriIndex = slot.get_or_insert_with(|| {
            let count = mesh.triangles.len().min(mesh.tri_face.len());
            FaceTriIndex::build(&mesh.tri_face[..count])
        });
        idx
    });
    let normal_near = |f: u32, q: Vec3| -> Option<Vec3> {
        let best = match index {
            Some(index) => index
                .for_face(f)
                .iter()
                .filter_map(|&ti| mesh.triangles.get(ti))
                .flat_map(|t| t.iter().copied())
                .filter_map(|v| Some((mesh.positions.get(v as usize)?.dist(q), *mesh.normals.get(v as usize)?)))
                .min_by(|x, y| x.0.total_cmp(&y.0)),
            None => mesh
                .triangles
                .iter()
                .zip(&mesh.tri_face)
                .filter(|(_, tf)| **tf == f)
                .flat_map(|(t, _)| t.iter().copied())
                .filter_map(|v| Some((mesh.positions.get(v as usize)?.dist(q), *mesh.normals.get(v as usize)?)))
                .min_by(|x, y| x.0.total_cmp(&y.0)),
        };
        best.and_then(|(_, n)| n.normalized())
    };
    let both = [first, mid];
    let sample = if p.len() == 2 { &both[..] } else { std::slice::from_ref(&mid) };
    sample.iter().all(|&q| matches!((normal_near(*a, q), normal_near(*b, q)), (Some(na), Some(nb)) if na.dot(nb) > cos))
}

/// A ray's frame for watertight triangle hits (scx-forms `view_queries::RayFrame`), on
/// SolidCraft's vectors.
pub struct RayFrame(solidcraft_kernel_services::forms_view_queries::RayFrame);

impl RayFrame {
    /// The frame of the ray from `o` along `dir`; `None` for a direction zero or not finite.
    pub fn new(o: Vec3, dir: Vec3) -> Option<Self> {
        solidcraft_kernel_services::forms_view_queries::RayFrame::new(crate::scx_values::point(o), crate::scx_values::vector(dir)).map(Self)
    }

    /// The distance along the ray to a triangle, in units of the direction's length.
    pub fn hit(&self, triangle: [Vec3; 3]) -> Option<f64> {
        self.0.hit(triangle.map(crate::scx_values::point))
    }

    /// The foremost hit among `triangles` and its index; the first wins a tie.
    pub fn nearest(&self, triangles: impl Iterator<Item = Option<[Vec3; 3]>>) -> Option<(f64, usize)> {
        self.0.nearest(triangles.map(|t| t.map(|t| t.map(crate::scx_values::point))))
    }
}

const RAY_DIRS: [Vec3; 3] = [Vec3::new(0.5773, 0.5774, 0.5776), Vec3::new(-0.6123, 0.3141, 0.7254), Vec3::new(0.2718, -0.8414, 0.4673)];

thread_local! {
    /// The walk stack of [`InsideIndex::contains`] on this thread, kept between calls.
    static INSIDE_STACK: std::cell::RefCell<Vec<(usize, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    /// The triangles [`InsideIndex::contains`] tested against a ray, on this thread (#28136).
    pub(crate) static TREE_TRIANGLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The boxes of its hierarchy it tested a ray against, on this thread.
    pub(crate) static TREE_BOXES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Point-in-mesh queries in bulk, with [`MeshGeom::contains`]'s answer bit for bit: the same three
/// rays and the same count of crossings, each ray testing only the triangles in the boxes it may
/// meet of a hierarchy over the triangles' coordinate boxes (#28136).
///
/// Why a triangle left out is never one [`ray_crosses`] counts: `ray_crosses` first refuses a
/// triangle by `solidcraft_math::interval::ray_bounds` on its coordinate box (the exact minimum and
/// maximum of its corners' coordinates), from 0 to infinity along the ray, and a box here is tested
/// with that same function, so no tolerance is left to add. Each box of the hierarchy is the exact
/// minimum and maximum of the boxes below it, so it holds the box of every triangle under it. For a
/// finite origin and direction the test passes a box whenever it passes a box that box holds: per
/// axis, a zero direction compares the origin with the box's sides; otherwise the slab is the sides
/// less the origin, divided by the direction, each step rounded outward to the next float and taken
/// as the whole line on an overflow, and every branch of those steps gives a larger interval for a
/// larger one; the slabs are then intersected. So a box the test refuses holds no triangle it
/// passes. Huge coordinates need no special case: an overflow gives the whole line, which refuses
/// nothing. A triangle with a corner that is not finite, which that argument does not cover, is
/// tested on every ray; a point that is not finite, or a mesh whose hierarchy could not be built,
/// is answered by the plain scan.
pub struct InsideIndex<'a> {
    mesh: &'a Mesh,
    /// The hierarchy over the triangles with finite corners; `None`: the plain scan answers.
    tree: Option<crate::Bvh>,
    /// The triangles with a corner that is not finite, which the hierarchy leaves out.
    loose: Vec<u32>,
}

impl<'a> InsideIndex<'a> {
    /// The index of `mesh`, as [`MeshGeom::inside_index`] builds it.
    fn new(mesh: &'a Mesh) -> InsideIndex<'a> {
        let triangles = mesh.triangle_indices();
        // The hierarchy numbers its items in `u32`.
        if u32::try_from(triangles.len()).is_err() {
            return InsideIndex { mesh, tree: None, loose: Vec::new() };
        }
        let mut loose = Vec::new();
        let boxes: Vec<Aabb3> = triangles
            .iter()
            .zip(0u32..)
            .map(|(t, i)| match mesh.tri(t) {
                Some(corners) if corners.iter().all(|p| p.is_finite()) => corners.into_iter().collect(),
                Some(_) => {
                    loose.push(i);
                    Aabb3::EMPTY
                }
                // `ray_crossings` skips a triangle whose corners are not all in the mesh.
                None => Aabb3::EMPTY,
            })
            .collect();
        InsideIndex { mesh, tree: crate::Bvh::try_new(&boxes).ok(), loose }
    }

    /// [`MeshGeom::contains`]: whether `p` is inside the mesh.
    pub fn contains(&self, p: Vec3) -> bool {
        let Some(tree) = self.tree.as_ref().filter(|_| p.is_finite()) else { return self.mesh.contains(p) };
        self.crossings(tree, p, &RAY_DIRS).iter().filter(|n| *n % 2 == 1).count() >= 2
    }

    /// [`MeshGeom::ray_crossings`] from `o` along each of `dirs`, all finite, in one walk of the
    /// hierarchy: a box carries the rays that may meet it and every box above it, so each ray
    /// tests the boxes and triangles its own walk would, on a stack kept between calls.
    fn crossings<const N: usize>(&self, tree: &crate::Bvh, o: Vec3, dirs: &[Vec3; N]) -> [usize; N] {
        const { assert!(N <= 32, "the rays of a walk are the bits of a u32") };
        let triangles = self.mesh.triangle_indices();
        let crosses = |i: u32, dir: Vec3| {
            #[cfg(test)]
            TREE_TRIANGLES.with(|n| n.set(n.get() + 1));
            triangles.get(i as usize).and_then(|t| self.mesh.tri(t)).is_some_and(|[a, b, c]| ray_crosses(a, b, c, o, dir))
        };
        let mut counts = dirs.map(|dir| self.loose.iter().filter(|&&i| crosses(i, dir)).count());
        let all = (0..N).fold(0u32, |m, k| m | (1 << k));
        let enter = |bounds: &Aabb3, mask: u32| {
            let kept = dirs
                .iter()
                .enumerate()
                .filter(|&(k, dir)| mask & (1 << k) != 0 && ray_may_meet(bounds, o, *dir))
                .fold(0u32, |m, (k, _)| m | (1 << k));
            (kept != 0).then_some(kept)
        };
        let item = |i: u32, mask: u32| {
            for (k, (dir, n)) in dirs.iter().zip(counts.iter_mut()).enumerate() {
                if mask & (1 << k) != 0 {
                    *n += usize::from(crosses(i, *dir));
                }
            }
        };
        INSIDE_STACK.with_borrow_mut(|stack| tree.visit_with(stack, all, enter, item));
        counts
    }
}

/// Whether the ray from `o` along `dir` may meet `bounds`: the certified slab test [`ray_crosses`]
/// starts with, on a box ([`InsideIndex`] says why it passes every box holding one it passes).
fn ray_may_meet(bounds: &Aabb3, o: Vec3, dir: Vec3) -> bool {
    use solidcraft_math::interval::{Interval, ray_bounds};
    #[cfg(test)]
    TREE_BOXES.with(|n| n.set(n.get() + 1));
    let side = |lo: f64, hi: f64| Interval { lo, hi };
    let slabs = [side(bounds.min.x, bounds.max.x), side(bounds.min.y, bounds.max.y), side(bounds.min.z, bounds.max.z)];
    ray_bounds(slabs, [o.x, o.y, o.z], [dir.x, dir.y, dir.z], Interval { lo: 0.0, hi: f64::INFINITY }).is_some()
}

/// Whether the ray from `o` along `dir` crosses the triangle `a b c` in front of `o`. Watertight:
/// a ray through an edge two triangles share crosses exactly one of them. Each edge's side of the
/// ray is the signed volume `dir · ((p - o) × (q - o))`, exactly antisymmetric in floating point
/// (swapping `p` and `q` negates every rounded term), so both triangles see one value with
/// opposite signs; a ray exactly on the edge's line is put on one side by the edge's endpoints
/// in lexicographic order, the same for both. A triangle the ray runs along is not crossed.
fn ray_crosses(a: Vec3, b: Vec3, c: Vec3, o: Vec3, dir: Vec3) -> bool {
    if !ray_meets_triangle_bounds(a, b, c, o, dir) {
        return false;
    }
    let side = |p: Vec3, q: Vec3| {
        let v = dir.dot((p - o).cross(q - o));
        if v != 0.0 { v > 0.0 } else { (p.x, p.y, p.z) < (q.x, q.y, q.z) }
    };
    let normal = (b - a).cross(c - a);
    let along = dir.dot(normal);
    if along == 0.0 || !along.is_finite() {
        return false;
    }
    let s = side(a, b);
    side(b, c) == s && side(c, a) == s && (a - o).dot(normal) / along > 0.0
}

/// Certify a possible crossing before using signed volumes. Subtracting a distant ray origin
/// can hide almost-point triangles' edge differences: cancellation then gives three agreeing
/// side signs for a ray nowhere near the triangle. Intersect the triangle's three coordinate
/// slabs, rounding each subtraction and division outwards, so this guard excludes only rays
/// that cannot reach its box. No triangle-size tolerance discards genuine small triangles;
/// the half-open edge ownership above still decides shared-edge and shared-vertex crossings.
fn ray_meets_triangle_bounds(a: Vec3, b: Vec3, c: Vec3, o: Vec3, dir: Vec3) -> bool {
    // scx's slab clip of the line against the triangle's box, widened by a few ulps of its
    // coordinates so rounding never excludes a ray that reaches it; a line scx cannot clip (a
    // direction too short) is left to the exact test below.
    use scx_num::extent3d::{Extent3d, LineHit};
    let Some(bounds) = Extent3d::hull([a, b, c].map(crate::scx_values::point)) else { return false };
    let scale = [a, b, c].iter().map(|p| p.x.abs().max(p.y.abs()).max(p.z.abs())).fold(0.0f64, f64::max);
    let Some(bounds) = bounds.expanded(4.0 * f64::EPSILON * scale.max(f64::MIN_POSITIVE)) else { return true };
    match bounds.intersect_line(crate::scx_values::point(o), crate::scx_values::vector(dir)) {
        Ok(LineHit::Miss) => false,
        Ok(LineHit::Touch { t }) => t >= 0.0,
        Ok(LineHit::Through { exit, .. }) => exit >= 0.0,
        Err(_) => true,
    }
}

#[cfg(test)]
#[path = "mesh_tests.rs"]
mod tests;

#[cfg(test)]
mod half_space_side_tests {
    use super::{Aabb3, Vec3};

    #[test]
    fn half_space_clearance_preserves_contact_and_requires_every_margin() {
        // A 3 by 4 box has diagonal 5, so the size margin is 6e-9.
        let b = Aabb3 { min: Vec3::ZERO, max: Vec3::new(3.0, 4.0, 0.0) };
        let small = Some([1e-10, 1e-10]);
        assert_eq!(b.half_space_side([-3.0, 0.0], None), Some(false));
        assert_eq!(b.half_space_side([0.0, 3.0], None), Some(true));
        assert_eq!(b.half_space_side([-1.0, 1.0], None), None);
        assert_eq!(b.half_space_side([-3.0, 0.0], small), None);
        assert_eq!(b.half_space_side([-3.0, -5e-9], small), None);
        assert_eq!(b.half_space_side([-3.0, -7e-9], small), Some(false));
        assert_eq!(b.half_space_side([7e-9, 3.0], small), Some(true));
        for margins in [[0.1, 0.2], [0.2, 0.1]] {
            assert_eq!(b.half_space_side([-3.0, -0.2], Some(margins)), None);
            assert_eq!(b.half_space_side([-3.0, -0.3], Some(margins)), Some(false));
        }
        for bad in [0.0, -1.0, f64::INFINITY, f64::NAN] {
            assert_eq!(b.half_space_side([-3.0, -1.0], Some([bad, 0.1])), None);
            assert_eq!(b.half_space_side([-3.0, -1.0], Some([0.1, bad])), None);
        }
        assert_eq!(b.half_space_side([-1.0, -3.0], small), None);
        assert_eq!(b.half_space_side([f64::NAN, -1.0], small), None);
        assert_eq!(Aabb3::EMPTY.half_space_side([-3.0, -1.0], small), None);
    }
}
