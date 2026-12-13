//! Make Symmetric: the controls go where the kernel puts them, the creases are copied with them, and
//! the partners are recorded so that later edits keep both sides alike ([`Symmetry::constrain`]).
use super::symmetry::Symmetry;
use super::{Cage, EdgeCrease, Result, SubdivisionError, VertexCrease, bad, key};
use cad_geom::symmetry::MirrorPlane;
use solidcraft_kernel::form_services::form_symmetry::{self as kernel, Symmetric, Unsymmetric};
pub use solidcraft_kernel::form_services::form_symmetry::{MirrorKeep, Report};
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
    let controls = kernel::Cage { points: &cage.points, faces: &cage.faces };
    made(cage, plane, kernel::mirrored(controls, plane, keep, tolerance).map_err(refused)?)
}

fn refused(why: Unsymmetric) -> SubdivisionError {
    SubdivisionError(match why {
        Unsymmetric::PlaneMisses => "the mirror plane does not pass through the Form".into(),
        Unsymmetric::NotMirrored => "the cage layout is not mirrored about this plane; both halves need the same faces, edges and points".into(),
        Unsymmetric::Across(pairs) => format!(
            "the mirror plane does not lie between the two halves of the cage (pairs of points that would meet on it or cross it: {pairs}); move the plane or keep the other side"
        ),
        Unsymmetric::TooMuchWork => "no pairing was found within the work limit; the cage is too large or has too many separate pieces".into(),
    })
}

/// Copies the creases and records the partners.
fn made(cage: &Cage, plane: MirrorPlane, Symmetric { points, partners, kept, report }: Symmetric) -> Result<Made> {
    let symmetry = Symmetry::of(plane, partners);
    let partner = |v: usize| symmetry.partners.get(v).copied().ok_or_else(|| bad("invalid mirror partner"));
    let ends = |ends: &[usize]| ends.iter().filter(|&&v| kept.get(v) == Some(&true)).count();
    let mut out = Cage { points, ..cage.clone() };
    let vertices: BTreeMap<usize, f64> = cage.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect();
    let copied = creases(&vertices, |&v| partner(v), |&v| ends(&[v]))?;
    if copied != vertices {
        out.vertex_creases = copied.into_iter().map(|(vertex, sharpness)| VertexCrease { vertex, sharpness }).collect();
    }
    let edges: BTreeMap<(usize, usize), f64> = cage.edge_creases.iter().map(|c| (key(c.edge[0], c.edge[1]), c.sharpness)).collect();
    let copied = creases(&edges, |&(a, b)| Ok(key(partner(a)?, partner(b)?)), |&(a, b)| ends(&[a, b]))?;
    if copied != edges {
        out.edge_creases = copied.into_iter().map(|((a, b), sharpness)| EdgeCrease { edge: [a, b], sharpness }).collect();
    }
    // Later edits find the partners again by position; they must find these.
    if symmetry.rederive(&out)?.partners != symmetry.partners {
        return Err(bad("symmetry cannot distinguish coincident cage vertices"));
    }
    Ok(Made { cage: out, symmetry, report })
}

/// The given creases on both copies. The copy with the most ends in the kept part decides, the sharper
/// one among equals.
fn creases<K: Copy + Ord>(given: &BTreeMap<K, f64>, image: impl Fn(&K) -> Result<K>, kept: impl Fn(&K) -> usize) -> Result<BTreeMap<K, f64>> {
    let mut out = BTreeMap::new();
    for creased in given.keys() {
        let copies = [*creased, image(creased)?];
        let most = copies.iter().map(&kept).max();
        let deciding = copies.iter().filter(|copy| Some(kept(copy)) == most);
        let sharpness = deciding.filter_map(|copy| given.get(copy).copied()).fold(0.0, f64::max);
        if sharpness > 0.0 {
            out.extend(copies.map(|copy| (copy, sharpness)));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
