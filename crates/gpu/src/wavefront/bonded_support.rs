//! Exact opposed-support bond geometry. This is a geometry certificate only:
//! it does not override the renderer's contact guard or assign a contact BRDF.
use robust::{Coord, orient2d};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::job::{CancelToken, ErrorCode, JobError, Result};

type Pt = [f64; 3];
type Face = [Pt; 3];
type P2 = [f64; 2];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BondHit {
    /// A named, certified glass primitive and strict interior of common area.
    Interior,
    /// Exact footprint or primitive edge: requires its own hit rule.
    Boundary,
    /// No common ownership for this point and primitive.
    Outside,
}

/// Retains the exact placed triangles and declares their original ordinals.
/// Fields intentionally private so callers cannot construct detached tags.
#[derive(Debug)]
pub struct BondedSupport {
    axis: usize,
    plane: f64,
    high: bool,
    footprint: [P2; 4],
    glass_faces: Vec<(usize, [P2; 3])>,
}

impl BondedSupport {
    pub(super) fn support_for_probe(&self) -> (usize,f64,bool) {
        (self.axis,self.plane,self.high)
    }

    pub(super) fn footprint_for_probe(&self) -> [[f64; 2]; 4] {
        self.footprint
    }

    pub(super) fn contains_glass_ordinal(&self, ordinal: usize) -> bool {
        self.glass_faces.binary_search_by_key(&ordinal, |&(i, _)| i).is_ok()
    }

    pub fn bonded_glass_primitive_count(&self) -> usize {
        self.glass_faces.len()
    }

    /// Does not round/project an off-plane point onto the declared support.
    /// The caller still needs a certified nearest hit from within the glass.
    pub fn classify_hit(&self, glass_ordinal: usize, p: Pt) -> BondHit {
        let Some((_, tri)) = self
            .glass_faces
            .binary_search_by_key(&glass_ordinal, |(i, _)| *i)
            .ok()
            .map(|i| self.glass_faces[i])
        else {
            return BondHit::Outside;
        };
        if !valid_point(p) || p[self.axis] != self.plane {
            return BondHit::Outside;
        }
        let p = project(p, self.axis);
        let a = point_class(&self.footprint, p);
        let b = point_class(&tri, p);
        match (a, b) {
            (BondHit::Outside, _) | (_, BondHit::Outside) => BondHit::Outside,
            (BondHit::Boundary, _) | (_, BondHit::Boundary) => BondHit::Boundary,
            _ => BondHit::Interior,
        }
    }

    /// Reproducible sample candidates, not an area estimate or an
    /// exhaustive inventory of accepted points.
    #[doc(hidden)]
    pub fn count_verified_center_witnesses(&self) -> usize {
        self.glass_faces
            .iter()
            .filter(|(index, face)| {
                let mut p = [0.; 3];
                p[self.axis] = self.plane;
                for k in 0..2 {
                    p[(self.axis + 1 + k) % 3] = (face[0][k] + face[1][k] + face[2][k]) / 3.;
                }
                self.classify_hit(*index, p) == BondHit::Interior
            })
            .count()
    }
}

fn invalid(s: &'static str) -> JobError {
    JobError::new(ErrorCode::InvalidScene, s)
}
fn valid_point(p: Pt) -> bool {
    p.into_iter()
        .all(|v| v.is_finite() && v.abs() <= 8192. && (v == 0. || v.abs() >= 2.0_f64.powi(-128)))
}
fn project(p: Pt, axis: usize) -> P2 {
    [p[(axis + 1) % 3], p[(axis + 2) % 3]]
}
fn side([x, y]: P2, [u, v]: P2, [a, b]: P2) -> f64 {
    orient2d(Coord { x, y }, Coord { x: u, y: v }, Coord { x: a, y: b })
}
fn turn(poly: &[P2], i: usize, p: P2) -> f64 {
    side(poly[i], poly[(i + 1) % poly.len()], p)
}
fn point_class(poly: &[P2], p: P2) -> BondHit {
    let mut boundary = false;
    for i in 0..poly.len() {
        let s = turn(poly, i, p);
        if s < 0. {
            return BondHit::Outside;
        }
        boundary |= s == 0.;
    }
    if boundary {
        BondHit::Boundary
    } else {
        BondHit::Interior
    }
}
fn positive_common_area(a: &[P2], b: &[P2]) -> bool {
    [(a, b), (b, a)]
        .into_iter()
        .all(|(p, q)| (0..p.len()).all(|i| q.iter().any(|&v| turn(p, i, v) > 0.)))
}
fn bounds(mesh: &[Face]) -> (Pt, Pt) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in mesh.iter().flatten() {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}
fn hull(mut ids: Vec<P2>) -> Result<[P2; 4]> {
    // All coordinates finite, signed zero is one geometric coordinate.
    ids.sort_by(|a, b| {
        a[0].partial_cmp(&b[0])
            .unwrap()
            .then(a[1].partial_cmp(&b[1]).unwrap())
    });
    ids.dedup();
    if ids.len() != 4 {
        return Err(invalid(
            "Bond carrier requires four distinct projected corners",
        ));
    }
    let half = |input: &mut dyn Iterator<Item = P2>| {
        let mut h = Vec::new();
        for p in input {
            while h.len() >= 2 && side(h[h.len() - 2], h[h.len() - 1], p) <= 0. {
                h.pop();
            }
            h.push(p);
        }
        h.pop();
        h
    };
    let mut polygon = half(&mut ids.iter().copied());
    polygon.extend(half(&mut ids.iter().rev().copied()));
    polygon
        .try_into()
        .map_err(|_| invalid("Bond carrier footprint must be strictly convex"))
}

fn certify_prism(carrier: &[Face], axis: usize, min: f64, max: f64) -> Result<[P2; 4]> {
    let bad = || invalid("Bond carrier requires one exact, closed, outward extruded quadrilateral");
    if carrier.len() != 12 || min >= max {
        return Err(bad());
    }
    let poly = hull(
        carrier
            .iter()
            .flatten()
            .map(|p| project(*p, axis))
            .collect(),
    )?;
    // Counterclockwise footprint on the upper cap. The remaining faces
    // are fixed outward 4-corner facets in the exact same coordinate chart.
    let cap_bottom = [3, 2, 1, 0];
    let cap_top = [4, 5, 6, 7];
    let facets = [
        cap_bottom,
        cap_top,
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let mut masks = [0u8; 6];
    for t in carrier {
        let mut ids = [0usize; 3];
        for (i, p) in t.iter().enumerate() {
            let height = if p[axis] == min {
                0
            } else if p[axis] == max {
                4
            } else {
                return Err(bad());
            };
            ids[i] = poly
                .iter()
                .position(|q| *q == project(*p, axis))
                .ok_or_else(bad)?
                + height;
        }
        let Some((facet, corners)) = facets
            .iter()
            .enumerate()
            .find(|(_, f)| ids.iter().all(|i| f.contains(i)))
        else {
            return Err(bad());
        };
        let [a, b, c] = ids.map(|id| corners.iter().position(|i| *i == id).unwrap());
        if a == b || b == c || c == a || (b + 4 - a) % 4 + (c + 4 - b) % 4 + (a + 4 - c) % 4 != 4 {
            return Err(bad());
        }
        let missing = (0..4).find(|j| *j != a && *j != b && *j != c).unwrap();
        let bit = 1 << missing;
        if masks[facet] & bit != 0 {
            return Err(bad());
        }
        masks[facet] |= bit;
    }
    if masks.iter().any(|m| !matches!(*m, 0b0101 | 0b1010)) {
        return Err(bad());
    }
    Ok(poly)
}

/// Certifies the actual positive-area patch for a closed retained glass shell
/// and a closed, opposite-sided opaque quadrilateral prism. No epsilon,
/// nearest-hit priority, refractive transition or material assumption.
#[doc(hidden)]
pub fn certify_bonded_support(
    glass: &[Face],
    carrier: &[Face],
    cancel: &CancelToken,
) -> Result<BondedSupport> {
    cancel.check()?;
    if !(13..=100_000).contains(&glass.len())
        || carrier.len() != 12
        || glass
            .iter()
            .chain(carrier)
            .flatten()
            .any(|&p| !valid_point(p))
    {
        return Err(invalid(
            "Bond support input is outside the exact certificate domain",
        ));
    }
    let (a_min, a_max) = bounds(glass);
    let (b_min, b_max) = bounds(carrier);
    let mut support = None;
    for axis in 0..3 {
        for high in [false, true] {
            let plane = if high { a_max[axis] } else { a_min[axis] };
            let opposite = if high { b_min[axis] } else { b_max[axis] };
            if plane == opposite {
                if support.is_some() {
                    return Err(invalid("Bond support requires one unique opposed plane"));
                }
                support = Some((axis, plane, high));
            }
        }
    }
    let (axis, plane, glass_high) =
        support.ok_or_else(|| invalid("Bond support requires exact opposed halfspaces"))?;
    let footprint = certify_prism(carrier, axis, b_min[axis], b_max[axis])?;
    let shell: Vec<_> = glass
        .iter()
        .map(|t| t.map(|[x, y, z]| Vec3::new(x, y, z)))
        .collect();
    super::closed_mesh::certify_placed_optical_shell(&shell, cancel)?;
    let mut glass_faces = Vec::new();
    for (i, t) in glass.iter().enumerate() {
        cancel.check()?;
        if t.iter().any(|p| p[axis] != plane) {
            continue;
        }
        let mut tri = t.map(|p| project(p, axis));
        let area = side(tri[0], tri[1], tri[2]);
        if (glass_high && area <= 0.) || (!glass_high && area >= 0.) {
            return Err(invalid(
                "Glass support triangle does not face the opaque support",
            ));
        }
        if area < 0. {
            tri.swap(1, 2);
        }
        if positive_common_area(&tri, &footprint) {
            glass_faces.push((i, tri));
        }
    }
    if glass_faces.is_empty() {
        return Err(invalid("There is no certified positive-area common patch"));
    }
    Ok(BondedSupport {
        axis,
        plane,
        high: glass_high,
        footprint,
        glass_faces,
    })
}
