//! Grooves that run round an axis, told from what they were taken for: a disc or a pipe flush in a
//! bevelled hole read as a tab in a slot and filled as a plain ring through both parts (B22-1), a
//! pipe's end read as the groove's wall (B22-2), and a bevel larger than its part's end read as one of
//! the part's two sides (B22-3, B22-7).

use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{dot, faces_beside, vsub};

/// The two sides of a round part one of whose two largest faces is a cone cut as a bevel, from its
/// `faces` by area, largest first: a disc's two flat faces, however small the bevel leaves one, and
/// of a bar its round side alone, with a pipe's bore. `None` for any other part: a cone's two walls
/// are its sides, and a post wider at its top than at its foot is no disc.
pub(super) fn sides_past_a_bevel(body: &Body, faces: &[(f64, usize)]) -> Option<Vec<usize>> {
    let &[(first_area, first), (second_area, second), ..] = faces else { return None };
    let cone = |f: usize| matches!(face_surface(body, f), Some(FaceSurface::Cone { .. }));
    let (side, area, bevel) = match (cone(first), cone(second)) {
        (false, true) => (first, first_area, second),
        (true, false) => (second, second_area, first),
        _ => return None,
    };
    let beside_bevel = faces_beside(body, &[bevel]);
    let flat = |f: usize| Some((body.face_plane_normal(f).ok().flatten()?.value, body.planar_face(f)?.origin));
    if let Some((n, o)) = flat(side) {
        let (back, at) = faces.iter().find_map(|&(_, f)| flat(f).filter(|(m, _)| dot(n, *m) < -0.999).map(|(_, at)| (f, at)))?;
        // a disc: thinner than the round of its larger face is wide
        let thick = dot(vsub([at.x, at.y, at.z], [o.x, o.y, o.z]), n).abs();
        let wide = 2.0 * (area / std::f64::consts::PI).sqrt();
        return (thick < wide && (beside_bevel.contains(&side) || beside_bevel.contains(&back))).then(|| vec![side, back]);
    }
    let round = |f: usize| matches!(face_surface(body, f), Some(FaceSurface::Cylinder { .. }));
    if side != first || !round(side) || !beside_bevel.contains(&side) {
        return None;
    }
    let bore = faces.iter().map(|&(_, f)| f).find(|&f| f != side && round(f) && !beside_bevel.contains(&f));
    Some(std::iter::once(side).chain(bore).collect())
}
