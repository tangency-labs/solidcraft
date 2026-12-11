//! Where the paired controls go.
use super::pairing::Pairing;
use super::Cage;
use cad_geom::ring::Ring;
use cad_geom::symmetry::MirrorPlane;
use cad_geom::vec_geom::Vec3Geom;
use cad_values::Vec3;

/// Two partners this close to the plane would end in one place.
const APART: f64 = 2e-6;

/// The mirrored positions. A control on the plane is projected onto it; of any other pair the `kept`
/// one stays, or both go to their mean. If that lies on the wrong side of the plane, the kept one
/// has strayed; it is placed by its neighbours instead. An error counts the pairs that could not be
/// placed, or all that strayed when the cage folds there.
pub(super) fn settled(
    cage: Cage<'_>,
    plane: &MirrorPlane,
    pairing: &Pairing,
    kept: &[bool],
) -> Result<Vec<Vec3>, usize> {
    let position = |v: usize| cage.points.get(v).copied().unwrap_or(Vec3::ZERO);
    let placed = |v: usize, p: Vec3| {
        if pairing.upper.get(v) == Some(&true) {
            plane.height(p) > APART
        } else {
            plane.height(p) < -APART
        }
    };
    let mut out = vec![None; cage.points.len()];
    let mut strays = Vec::new();
    let is_kept = |v: usize| kept.get(v) == Some(&true);
    let pairs = pairing.partners.iter().copied().enumerate();
    for (first, second) in pairs.filter(|(first, second)| first <= second) {
        let [v, partner] = if is_kept(first) {
            [first, second]
        } else {
            [second, first]
        };
        let p = if v == partner {
            plane.project(position(v))
        } else if is_kept(partner) {
            (position(v) + plane.reflect(position(partner))) / 2.0
        } else {
            position(v)
        };
        if v == partner || placed(v, p) {
            spread(&mut out, plane, [v, partner], p);
        } else {
            strays.push([v, partner]);
        }
    }
    let strayed = strays.len();
    while !strays.is_empty() {
        let before = strays.len();
        strays.retain(|&[v, partner]| {
            let image = |v: usize| Some(plane.reflect(position(*pairing.partners.get(v)?)));
            let place = beside(&out, pairing, v, |v| Some(position(v)))
                .filter(|&p| placed(v, p))
                .or_else(|| beside(&out, pairing, v, image).filter(|&p| placed(v, p)));
            if let Some(p) = place {
                spread(&mut out, plane, [v, partner], p);
            }
            place.is_none()
        });
        if strays.len() == before {
            return Err(before);
        }
    }
    let placed = out.into_iter().enumerate();
    let points: Vec<Vec3> = placed
        .map(|(v, p)| p.unwrap_or_else(|| position(v)))
        .collect();
    if strayed > 0 && folded(cage, plane, &pairing.partners, &points) {
        return Err(strayed);
    }
    Ok(points)
}

/// Puts the first of two partners at `p` and the other one at its mirror image.
fn spread(out: &mut [Option<Vec3>], plane: &MirrorPlane, [v, partner]: [usize; 2], p: Vec3) {
    for (v, p) in [(partner, plane.reflect(p)), (v, p)] {
        if let Some(slot) = out.get_mut(v) {
            *slot = Some(p);
        }
    }
}

/// Where one `half` puts control `v`: moved as its neighbours in that half have to move to where they
/// are settled. Of their moves the one nearest to all others counts, so one neighbour that was pulled
/// away does not.
fn beside(
    out: &[Option<Vec3>],
    pairing: &Pairing,
    v: usize,
    half: impl Fn(usize) -> Option<Vec3>,
) -> Option<Vec3> {
    let moves: Vec<Vec3> = pairing
        .neighbours
        .get(v)?
        .iter()
        .filter(|&&w| pairing.partners.get(w) != Some(&w))
        .filter_map(|&w| Some((*out.get(w)?)? - half(w)?))
        .collect();
    let apart = |a: &Vec3| moves.iter().map(|b| a.dist(*b)).sum::<f64>();
    let by = moves.iter().min_by(|a, b| apart(a).total_cmp(&apart(b)))?;
    Some(half(v)? + *by)
}

/// Whether a face points the other way than it and its mirror image did.
fn folded(cage: Cage<'_>, plane: &MirrorPlane, partners: &[usize], after: &[Vec3]) -> bool {
    let area = |points: &[Vec3], face: &mut dyn Iterator<Item = usize>| {
        let corners = face.filter_map(|v| points.get(v).copied());
        corners.collect::<Ring<Vec3>>().area_vector()
    };
    cage.faces.iter().any(|face| {
        let corners = || face.iter().copied();
        // The image of a face runs around it the other way.
        let images = corners().rev().filter_map(|v| partners.get(v).copied());
        let now = area(after, &mut corners());
        area(cage.points, &mut corners()).dot(now) < 0.0
            && plane
                .reflect_vector(area(cage.points, &mut images.into_iter()))
                .dot(now)
                < 0.0
    })
}
