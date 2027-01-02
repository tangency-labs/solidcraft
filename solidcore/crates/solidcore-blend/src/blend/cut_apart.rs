//! Not upstream (solidcraft#40576): whether a blend did nothing but cut its body apart, or kept the
//! piece beside it instead of the body.

use crate::blend::chamfer_side::wedge_at;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::{brep_volume_default, edge_length};
use crate::math::{det, PI};
use crate::query::api_queries::{brep_material_census, face_bounding_box};
use crate::topology::{edge, Brep, EdgeId, FaceId};

/// The share of a body's volume up to which two volumes are taken as the same.
const SAME_VOLUME: f64 = 1e-9;

/// The share of the chip's own measure, size squared times length, up to which [`only_cut_apart`]
/// takes nothing as taken off: in a large body a thin web's whole chip is under [`SAME_VOLUME`].
const NO_CHIP: f64 = 1e-3;

/// How many of the chip's own measures a chamfer may take off ([`takes_too_much`]). Its section is
/// under half of one setback times the other. By a distance and an angle the other can be many times
/// the distance: there as many of the strip's own volume may go as well ([`strip_by_angle`]).
const MOST_CHIPS: f64 = 4.0;

/// At how many points of an edge [`strip_by_angle`] reads the wedge between its faces.
const STRIP_STATIONS: u32 = 64;

/// Whether the chamfer `after` is the body `before` cut into more solids, with nothing taken off
/// or filled in: the chamfer's face splits the body and the chip it should have taken stays
/// beside it (solidcraft#40576). A chamfer that cuts a part in two takes its chip off, and is one.
/// `picked` are the chamfered edges of `before`, `sizes` theirs. `false` where the solids can't be
/// counted or a volume or a length can't be measured: the chamfer then stands as it was built.
///
/// # Errors
/// A cancellation.
pub fn only_cut_apart(
    k: &Kernel,
    before: &Brep,
    after: &Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<bool> {
    let counted =
        brep_material_census(before).and_then(|was| Ok((was, brep_material_census(after)?)));
    match counted {
        Ok(((was, _), (now, _))) if now > was => {}
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(_) | Err(_) => return Ok(false),
    }
    let Some((was, moved, chip)) = moved_and_chip(k, before, after, picked, sizes)? else {
        return Ok(false);
    };
    Ok(moved <= SAME_VOLUME * was.abs() && moved <= NO_CHIP * chip)
}

/// The share of `before` that the chamfer `after` of `picked` took off, or filled in, where that is far
/// more than a chip along those edges, each its size longer, can hold ([`MOST_CHIPS`]): the piece beside
/// the chamfer was kept instead of the body. `sizes` are the edges' distances, the larger of two. `None`
/// where it is no more than that, and where a volume or a length can't be measured.
///
/// For a chamfer by a distance and an angle `strip` is the volume of its strip ([`strip_by_angle`]), and
/// [`MOST_CHIPS`] of it may go where that is more: close to the largest angle the edge allows, the
/// distance alone says far too little (solidcraft#46379). So wide a limit can hold all of a small body.
/// Where more than half of it is gone and what is left is no more than such a strip either, it is the
/// strip that was kept.
///
/// # Errors
/// A cancellation.
pub fn takes_too_much(
    k: &Kernel,
    before: &Brep,
    after: &Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    strip: Option<f64>,
) -> Result<Option<f64>> {
    // a chamfer runs on past a short edge's ends by about its size
    let past: f64 = sizes.iter().map(|size| size * size * size).sum();
    let moved = moved_and_chip(k, before, after, picked, sizes)?;
    Ok(moved.and_then(|(was, moved, chip)| {
        let by_distance = MOST_CHIPS * (chip + past);
        let most = by_distance.max(MOST_CHIPS * strip.unwrap_or(0.0));
        let share = moved / was.abs();
        let left = (1.0 - share).abs() * was.abs();
        let too_much = moved > most || (moved > by_distance && share > 0.5 && left <= most);
        (moved > SAME_VOLUME * was.abs() && too_much).then_some(share)
    }))
}

/// The volume of the strips a chamfer by `distance` along the faces `first` of the edges `picked`, at
/// `angle` (radians) to them, takes off `b`, each face taken as its tangent plane at the edge. `None`
/// where an edge can't be read.
///
/// In a section square to the edge the two faces and the chamfer are a triangle: the wedge `w` between
/// the faces at the edge, `angle` at the foot on the first face and so `pi - w - angle` at the other.
/// The second side is then `distance sin(angle) / sin(w + angle)`, and the area half of both sides times
/// `sin(w)`. It grows without bound as `w + angle` nears `pi`: no second side is longer than its face
/// reaches, so it stops there.
///
/// # Errors
/// A cancellation.
pub fn strip_by_angle(
    k: &Kernel,
    b: &Brep,
    picked: &[EdgeId],
    first: &[FaceId],
    distance: f64,
    angle: f64,
) -> Result<Option<f64>> {
    let read = || -> Result<f64> {
        let mut b = b.clone_standing_for_self()?;
        let mut total = 0.0;
        for (&e, &first) in picked.iter().zip(first) {
            let length = edge_length(k, &b, e, 1e-6)?;
            let mut reach = 0.0_f64;
            for face in edge::faces(&b, e, None)? {
                if face != first {
                    let span = face_bounding_box(k, &b, face, false)?;
                    reach = reach.max((span.max() - span.min()).length());
                }
            }
            let along = b.edge(e)?.interval;
            let mut area = 0.0;
            for i in 0..STRIP_STATIONS {
                let t = along.evaluate((f64::from(i) + 0.5) / f64::from(STRIP_STATIONS));
                // (the normals' angle is the supplement of the wedge)
                let wedge = PI - wedge_at(k, &mut b, e, t)?;
                let closing = det::sin(wedge + angle);
                let second = if wedge + angle < PI && closing > 0.0 {
                    (distance * det::sin(angle) / closing).min(reach)
                } else {
                    reach
                };
                area += 0.5 * distance * second * det::sin(wedge);
            }
            total += area / f64::from(STRIP_STATIONS) * length;
        }
        Ok(total)
    };
    match read() {
        Ok(total) => Ok(total.is_finite().then_some(total)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The volume of `before`, by how much that of `after` differs from it, and the chip's own measure:
/// size squared times length over the edges `picked`. `None` where one can't be measured.
fn moved_and_chip(
    k: &Kernel,
    before: &Brep,
    after: &Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<Option<(f64, f64, f64)>> {
    let mut volumes = [0.0; 2];
    for (volume, body) in volumes.iter_mut().zip([before, after]) {
        let measured = body
            .clone_standing_for_self()
            .and_then(|mut b| brep_volume_default(k, &mut b, 1e-10));
        *volume = match measured {
            Ok(measured) => measured,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
    }
    let mut chip = 0.0;
    for (&edge, size) in picked.iter().zip(sizes) {
        match edge_length(k, before, edge, 1e-6) {
            Ok(length) => chip += size * size * length,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        }
    }
    let [was, now] = volumes;
    Ok(Some((was, (was - now).abs(), chip)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::create_box;
    use crate::Vec3;

    /// Two square faces at 1, 2 and 3 long edges: the second side is `distance tan(angle)`, and the
    /// strip half of both sides times the length. Close to 90 degrees, and past it, the second side is
    /// as long as its face reaches at most.
    #[test]
    fn a_strip_by_an_angle_is_half_of_both_sides_and_ends_with_its_face() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 2.0, 3.0).unwrap();
        for &e in b.edge_list() {
            let length = edge_length(&k, &b, e, 1e-6).unwrap();
            let sides = edge::faces(&b, e, None).unwrap();
            for (first, other) in [(sides[0], sides[1]), (sides[1], sides[0])] {
                let strip = |degrees: f64| {
                    strip_by_angle(&k, &b, &[e], &[first], 0.1, degrees.to_radians())
                        .unwrap()
                        .unwrap()
                };
                let right = 0.5 * 0.1 * 0.1 * 3.0_f64.sqrt() * length;
                assert!(
                    (strip(60.0) - right).abs() < 1e-9,
                    "{} {right}",
                    strip(60.0)
                );
                let span = face_bounding_box(&k, &b, other, false).unwrap();
                let reach = (span.max() - span.min()).length();
                let most = 0.5 * 0.1 * reach * length;
                for degrees in [89.9, 95.0] {
                    let got = strip(degrees);
                    assert!((got - most).abs() < 1e-9, "{degrees}: {got} {most}");
                }
            }
        }
    }
}
