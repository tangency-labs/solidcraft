//! Plug welds in a curved plate (B24-9): a hole through a tube's wall, a sleeve or a rolled plate, one
//! of whose two ends at least is no flat face, over the part it lies on. The fill is the plate healed
//! over the hole ([`solidcraft_kernel::delete_faces`]) less the plate itself, so its two ends run on in
//! the plate's own faces, whatever their shape and the hole's walls.
//!
//! Built flush and to the full depth: a dome needs a flat face, and a partial depth a flat bottom.

use solidcraft_kernel::Body;

use super::{Result, edge_faces, face_loops};

/// A hole read from the plate alone: its faces, and the two faces it opens onto with its rim on each.
struct Walls {
    faces: Vec<usize>,
    ends: [(usize, Vec<usize>); 2],
}

/// A hole of a curved plate as the plate alone shows it.
pub struct CurvedOpening {
    /// Its walls.
    pub faces: Vec<usize>,
    /// The two faces it opens onto.
    pub ends: [usize; 2],
    /// A point of its rim on each.
    pub rims: [[f64; 3]; 2],
}

/// The holes of `t` that open onto a face that is not flat, whatever lies under them.
///
/// # Errors
/// The errors of the kernel calls.
pub fn openings(t: &Body) -> Result<Vec<CurvedOpening>> {
    let mut out = Vec::new();
    for w in all_walls(t)? {
        let [(a, one), (z, other)] = &w.ends;
        let (Some(&one), Some(&other)) = (one.first(), other.first()) else { continue };
        out.push(CurvedOpening { ends: [*a, *z], rims: [super::edge_middle(t, one)?, super::edge_middle(t, other)?], faces: w.faces });
    }
    Ok(out)
}

/// The holes of `t` that open onto a face that is not flat, each once.
fn all_walls(t: &Body) -> Result<Vec<Walls>> {
    let loops: Vec<Vec<Vec<usize>>> = (0..t.face_count()).map(|f| outer_first(t, f)).collect();
    let mut found: Vec<Walls> = Vec::new();
    for (end, own) in loops.iter().enumerate() {
        if own.len() < 2 || t.face_plane_normal(end)?.is_some() {
            continue;
        }
        for rim in own.iter().skip(1) {
            if let Some(w) = walls(t, &loops, end, rim)
                && !found.iter().any(|o| o.faces == w.faces)
            {
                found.push(w);
            }
        }
    }
    Ok(found)
}

/// The loops of face `f`, the outer one first: on a face closed round a tube that is the loop with the
/// seam in it, an edge with the face on both sides.
fn outer_first(t: &Body, f: usize) -> Vec<Vec<usize>> {
    let mut loops = face_loops(t, f);
    if let Some(k) = loops.iter().position(|l| l.iter().any(|&e| edge_faces(t, e).iter().all(|&g| g == f))) {
        loops.swap(0, k);
    }
    loops
}

/// The walls of the hole whose rim on face `end` is `rim`, an inner loop of it, and the one other face
/// it opens onto. `None`: it runs out at a side of the part, is blind, or branches.
fn walls(t: &Body, loops: &[Vec<Vec<usize>>], end: usize, rim: &[usize]) -> Option<Walls> {
    let mut faces: Vec<usize> = Vec::new();
    let mut far: Option<(usize, Vec<usize>)> = None;
    let mut edges = rim.to_vec();
    while let Some(e) = edges.pop() {
        for f in edge_faces(t, e) {
            if faces.contains(&f) || (f == end && rim.contains(&e)) {
                continue;
            }
            if f == end {
                return None;
            }
            let own = loops.get(f)?;
            // a face met at an inner loop is one the hole opens onto; any other is a wall of it
            let Some(opens) = own.iter().skip(1).find(|l| l.contains(&e)) else {
                faces.push(f);
                edges.extend(own.iter().flatten());
                continue;
            };
            match far.as_ref().map(|(g, l)| *g == f && l.contains(&e)) {
                None => far = Some((f, opens.clone())),
                Some(true) => {}
                Some(false) => return None,
            }
        }
    }
    faces.sort_unstable();
    Some(Walls { faces, ends: [(end, rim.to_vec()), far?] })
}
