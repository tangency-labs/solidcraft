//! Make Symmetric and Make Circular: the controls go where the kernel puts them, the creases are
//! copied with them, and the partners are recorded so that later edits keep the copies alike
//! ([`Symmetry::constrain`]).
use super::symmetry::Symmetry;
use super::{Cage, EdgeCrease, Result, SubdivisionError, VertexCrease, bad, key};
use cad_geom::cage_symmetry::{self as kernel, Symmetric, Unsymmetric};
pub use cad_geom::cage_symmetry::{CircularKeep, MirrorKeep, Report};
use cad_geom::symmetry::{CircularAxis, MirrorPlane, SymmetryMap};
use solidcraft_geom::CollectBTree as _;
use std::collections::BTreeMap;

/// A cage made symmetric.
#[derive(Debug)]
pub struct Made {
    pub cage: Cage,
    pub symmetry: Symmetry,
    pub report: Report,
}

/// Mirror a cage about `plane`; `tolerance` only says which differences the report counts.
pub fn mirror(cage: &Cage, plane: MirrorPlane, keep: MirrorKeep, tolerance: f64) -> Result<Made> {
    cage.validate()?;
    made(cage, SymmetryMap::Mirror(plane), kernel::mirrored(controls(cage), plane, keep, tolerance).map_err(refused)?)
}

/// Repeat a cage around `axis`, with `tolerance` as for [`mirror`].
pub fn repeat(cage: &Cage, axis: CircularAxis, keep: CircularKeep, tolerance: f64) -> Result<Made> {
    cage.validate()?;
    made(cage, SymmetryMap::Circular(axis), kernel::repeated(controls(cage), axis, keep, tolerance).map_err(refused)?)
}

fn controls(cage: &Cage) -> kernel::Cage<'_> {
    kernel::Cage { points: &cage.points, faces: &cage.faces }
}

fn refused(why: Unsymmetric) -> SubdivisionError {
    SubdivisionError(match why {
        Unsymmetric::PlaneMisses => "the mirror plane does not pass through the Form".into(),
        Unsymmetric::AxisMisses => "the circular symmetry axis does not pass through the Form".into(),
        Unsymmetric::NotMirrored => "the cage layout is not mirrored about this plane; both halves need the same faces, edges and points".into(),
        Unsymmetric::Across(pairs) => format!(
            "the mirror plane does not lie between the two halves of the cage (pairs of points that would meet on it or cross it: {pairs}); move the plane or keep the other side"
        ),
        Unsymmetric::NotRepeated { sectors, fits } => {
            let others = match fits.as_deref() {
                None => "; the cage is too large to try other numbers".into(),
                Some([]) => ", nor any other number of times; every sector needs the same faces, edges and points".into(),
                Some([one]) => format!("; it repeats {one} times"),
                Some([many @ .., last]) => {
                    let many: Vec<_> = many.iter().map(usize::to_string).collect();
                    format!("; it repeats {} or {last} times", many.join(", "))
                }
            };
            format!("the cage layout does not repeat {sectors} times around this axis{others}")
        }
        // Names what is tested. Copies that overlap anywhere else are made, so it promises no more.
        Unsymmetric::Folded => "the result would fold (a face turned over, an edge across the axis, or the axis through a face that is not its own \
                                copy); move the axis to the middle of the cage, keep another sector or average all sectors"
            .into(),
        Unsymmetric::OnAxis(groups) => format!(
            "points that belong around the axis would meet their copies on it (groups of copies: {groups}); move them off the axis, keep one sector \
             instead of the average or move the axis"
        ),
        Unsymmetric::NoControl => "the point that names the kept sector does not exist".into(),
        Unsymmetric::NoSector => "the point that names the kept sector lies on the axis or belongs there; choose another one".into(),
        Unsymmetric::TooMuchWork => "no pairing was found within the work limit; the cage is too large or has too many separate pieces".into(),
    })
}

/// Copies the creases and records the partners.
fn made(cage: &Cage, map: SymmetryMap, Symmetric { points, partners, kept, report }: Symmetric) -> Result<Made> {
    let symmetry = Symmetry::of(map, partners);
    let ends = |ends: &[usize]| ends.iter().filter(|&&v| kept.get(v) == Some(&true)).count();
    let mut out = Cage { points, ..cage.clone() };
    let vertices: BTreeMap<usize, f64> = cage.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect_btree_map();
    let copied = creases(&vertices, &symmetry, |&v| symmetry.image(v), |&v| ends(&[v]))?;
    if copied != vertices {
        out.vertex_creases = copied.into_iter().map(|(vertex, sharpness)| VertexCrease { vertex, sharpness }).collect();
    }
    let edges: BTreeMap<(usize, usize), f64> = cage.edge_creases.iter().map(|c| (key(c.edge[0], c.edge[1]), c.sharpness)).collect_btree_map();
    let copied = creases(&edges, &symmetry, |&(a, b)| Ok(key(symmetry.image(a)?, symmetry.image(b)?)), |&(a, b)| ends(&[a, b]))?;
    if copied != edges {
        out.edge_creases = copied.into_iter().map(|((a, b), sharpness)| EdgeCrease { edge: [a, b], sharpness }).collect();
    }
    // Later edits find the partners again by position; they must find these.
    if symmetry.rederive(&out)?.partners != symmetry.partners {
        return Err(bad("symmetry cannot distinguish coincident cage vertices"));
    }
    Ok(Made { cage: out, symmetry, report })
}

/// The given creases on all copies. The copies with the most ends in the kept part decide, and the
/// sharpest of them.
fn creases<K: Copy + Ord>(
    given: &BTreeMap<K, f64>,
    symmetry: &Symmetry,
    next: impl Fn(&K) -> Result<K>,
    kept: impl Fn(&K) -> usize,
) -> Result<BTreeMap<K, f64>> {
    let mut out = BTreeMap::new();
    for &creased in given.keys() {
        let mut copies = vec![creased];
        for _ in 1..symmetry.order() {
            copies.push(next(copies.last().unwrap_or(&creased))?);
        }
        let most = copies.iter().map(&kept).max();
        let deciding = copies.iter().filter(|copy| Some(kept(copy)) == most);
        let sharpness = deciding.filter_map(|copy| given.get(copy).copied()).fold(0.0, f64::max);
        if sharpness > 0.0 {
            out.extend(copies.into_iter().map(|copy| (copy, sharpness)));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
