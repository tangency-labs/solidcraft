//! The router's planar fills, as `solidcraft_kernel::tessellate`: closed planar loops, or the
//! union of planar regions, filled with triangles (`scx_tess::cdt`, `scx_planar::boolean`).

use scx_num::units::Resolution;
use scx_num::vector2d::Point2;
use scx_planar::{Region, RegionOp, Segment};

pub use solidcraft_kernel_api::tessellate::{PlanarFill, TessRefused};

/// The loop's points, a closing point that repeats the first dropped.
fn loop_points(lp: &[[f64; 2]]) -> &[[f64; 2]] {
    match lp {
        [first, .., last] if first == last => &lp[..lp.len() - 1],
        _ => lp,
    }
}

/// `loops` (each closed) filled by scx's constrained triangulation: its points as given and the
/// triangles inside an odd number of loops.
fn fill(loops: &[&[[f64; 2]]]) -> Result<PlanarFill, TessRefused> {
    let mut points = Vec::new();
    let mut segments = Vec::new();
    let mut index: std::collections::HashMap<(u64, u64), u32> = std::collections::HashMap::new();
    for lp in loops {
        let lp = loop_points(lp);
        if lp.len() < 3 {
            return Err(TessRefused(format!("a boundary of {} points: a fill needs at least three", lp.len())));
        }
        // A loop that passes one place twice (a pinch) names that point once: scx's
        // triangulation refuses two points at the same coordinates.
        let mut ids = Vec::with_capacity(lp.len());
        for &[x, y] in lp {
            let key = (x.to_bits(), y.to_bits());
            let id = match index.get(&key) {
                Some(id) => *id,
                None => {
                    let id = u32::try_from(points.len()).map_err(|_| TessRefused("too many points".into()))?;
                    points.push(Point2::new(x, y));
                    index.insert(key, id);
                    id
                }
            };
            ids.push(id);
        }
        let n = ids.len();
        segments.extend((0..n).map(|i| [ids[i], ids[(i + 1) % n]]).filter(|[a, b]| a != b));
    }
    let mut budget = crate::scx::budget();
    let triangles = scx_tess::cdt::triangulate(&points, &segments, &mut budget).map_err(|e| TessRefused(e.to_string()))?;
    Ok((points.into_iter().map(|p| [p.x, p.y]).collect(), triangles))
}

/// Closed planar boundary loops filled, their holes kept: the first loop is the outer boundary,
/// the rest are holes.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn triangulate_planar(loops: &[Vec<[f64; 2]>]) -> Result<PlanarFill, TessRefused> {
    if loops.is_empty() {
        return Err(TessRefused("no boundary to fill".into()));
    }
    let loops: Vec<&[[f64; 2]]> = loops.iter().map(Vec::as_slice).collect();
    fill(&loops)
}

/// `mesh`, a display mesh, thinned to at most `max_triangles` triangles by the least of `fractions`
/// (parts of its longest side) that gets there and that `accept` takes: its faces' outlines and flat
/// faces only, every face kept, the surface within that fraction. `planar` says what is known of a
/// face's exact surface. `None` where no fraction gets there, or the mesh is not closed. For drawing
/// only.
pub fn thin_mesh_to_fit(
    mesh: &solidcraft_values::Mesh,
    max_triangles: usize,
    fractions: &[f64],
    planar: &dyn Fn(u32) -> Option<bool>,
    accept: &dyn Fn(&solidcraft_values::Mesh) -> bool,
) -> Option<solidcraft_values::Mesh> {
    crate::feature_simplify::thin_mesh_to_fit(mesh, max_triangles, fractions, planar, &|loops| triangulate_planar(loops).ok(), accept)
}

/// A polygon's closed loop as scx's line segments.
fn polygon(lp: &[[f64; 2]]) -> Vec<Segment> {
    let lp = loop_points(lp);
    let p = |i: usize| {
        let [x, y] = lp[i % lp.len()];
        Point2::new(x, y)
    };
    (0..lp.len()).map(|i| Segment::line(p(i), p(i + 1))).collect()
}

/// The union of planar regions (each an outer loop, then its holes) filled: the regions merged
/// by scx's planar Boolean, then each piece filled.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn triangulate_union(regions: &[Vec<Vec<[f64; 2]>>]) -> Result<PlanarFill, TessRefused> {
    let res = Resolution::DEFAULT;
    let mut checked = Vec::with_capacity(regions.len());
    for region in regions {
        let (outer, holes) = region.split_first().ok_or_else(|| TessRefused("a region without an outline".into()))?;
        if loop_points(outer).len() < 3 || holes.iter().any(|h| loop_points(h).len() < 3) {
            return Err(TessRefused("a boundary of fewer than three points".into()));
        }
        let stop = crate::scx::call_stop();
        let mut budget = crate::scx::budget();
        match Region::new(polygon(outer), holes.iter().map(|h| polygon(h)).collect(), res) {
            Ok(made) => checked.push(made),
            // Holes that cross the outline or each other make no region (scx_planar refuses
            // them by design): the region is then its outline less its holes, by the Boolean.
            Err(_) if !holes.is_empty() => {
                let outline = Region::new(polygon(outer), Vec::new(), res).map_err(|e| TessRefused(e.to_string()))?;
                let cuts = holes
                    .iter()
                    .map(|h| Region::new(polygon(h), Vec::new(), res))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| TessRefused(e.to_string()))?;
                let cuts: Vec<&Region> = cuts.iter().collect();
                let left =
                    scx_planar::boolean(&[&outline], &cuts, RegionOp::Subtract, res, &mut budget, &stop).map_err(|e| TessRefused(e.to_string()))?;
                checked.extend(left.into_iter().map(|piece| piece.region));
            }
            Err(e) => return Err(TessRefused(e.to_string())),
        }
    }
    let operands: Vec<&Region> = checked.iter().collect();
    let stop = crate::scx::call_stop();
    let mut budget = crate::scx::budget();
    let pieces = scx_planar::boolean(&operands, &[], RegionOp::Union, res, &mut budget, &stop).map_err(|e| TessRefused(e.to_string()))?;
    let mut points: Vec<[f64; 2]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut index: std::collections::HashMap<(u64, u64), u32> = std::collections::HashMap::new();
    for piece in &pieces {
        let loops: Vec<Vec<[f64; 2]>> = std::iter::once(piece.region.outer())
            .chain(piece.region.holes())
            .map(|l| l.segments().iter().map(|s| [s.start().x, s.start().y]).collect())
            .collect();
        let loops: Vec<&[[f64; 2]]> = loops.iter().map(Vec::as_slice).collect();
        let (p, t) = fill(&loops)?;
        // Pieces that touch at a point share that point, as one triangulation of them all would.
        let mut ids = Vec::with_capacity(p.len());
        for [x, y] in p {
            let id = match index.get(&(x.to_bits(), y.to_bits())) {
                Some(id) => *id,
                None => {
                    let id = u32::try_from(points.len()).map_err(|_| TessRefused("too many points".into()))?;
                    points.push([x, y]);
                    index.insert((x.to_bits(), y.to_bits()), id);
                    id
                }
            };
            ids.push(id);
        }
        let id = |k: u32| ids.get(k as usize).copied().ok_or_else(|| TessRefused("a triangle names a point not given".into()));
        for [a, b, c] in t {
            triangles.push([id(a)?, id(b)?, id(c)?]);
        }
    }
    Ok((points, triangles))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_with_a_hole_and_two_overlapping_squares_fill() {
        let square = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let hole = vec![[1.0, 1.0], [1.0, 2.0], [2.0, 2.0], [2.0, 1.0]];
        let (points, triangles) = triangulate_planar(&[square.clone(), hole]).unwrap();
        assert_eq!(points.len(), 8);
        assert_eq!(triangles.len(), 8);
        let other = vec![[3.0, 0.0], [6.0, 0.0], [6.0, 3.0], [3.0, 3.0]];
        let (_, union) = triangulate_union(&[vec![square], vec![other]]).unwrap();
        assert!(!union.is_empty());
        assert!(triangulate_planar(&[]).is_err());
    }
}
