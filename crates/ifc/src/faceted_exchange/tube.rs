use super::math::Vec3Math;
use super::mesh::{Mesh, Refusal};
use solidcraft_kernel::api::Vec3;

/// Why a tube is not built.
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum TubeRefusal {
    /// The path, radius or result size the facet services refuse.
    #[error(transparent)]
    Facets(#[from] Refusal),
    /// A bend's mitre reaches past the leg beside it, so the wall along that leg would fold
    /// back through itself: the bar is thicker than the bend is wide.
    #[error("a bend's mitre reaches past the {leg_mm:.3} mm leg from path point {from}, folding the wall; a radius under {radius_mm} mm builds")]
    MitrePastLeg { from: usize, leg_mm: f64, radius_mm: f64 },
}

/// A round bar of `radius` along `path`, closed at both ends.
pub fn tube(path: &[[f64; 3]], radius: f64, sides: u32) -> Result<Mesh, TubeRefusal> {
    if !radius.is_finite() || radius <= 0. || sides < 3 || !path.iter().flatten().all(|x| x.is_finite()) {
        return Err(Refusal::Invalid.into());
    }
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let add = |a: [f64; 3], b: [f64; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unit = |v: [f64; 3]| {
        let len = dot(v, v).sqrt();
        (len.is_finite() && len > 1e-9).then(|| v.map(|c| c / len))
    };
    let mut points = Vec::new();
    let mut numbers = Vec::new();
    for (number, p) in path.iter().enumerate() {
        if let Some(&last) = points.last() {
            let delta = sub(*p, last);
            let length = dot(delta, delta).sqrt();
            if !length.is_finite() {
                return Err(Refusal::Invalid.into());
            }
            if length <= 1e-9 {
                continue;
            }
        }
        points.push(*p);
        numbers.push(number);
    }
    let (Some(&head), Some(&tail)) = (points.first(), points.last()) else {
        return Err(Refusal::Invalid.into());
    };
    if points.len() < 2 {
        return Err(Refusal::Invalid.into());
    }
    points.len().checked_mul(sides as usize).and_then(|n| n.checked_add(2)).and_then(|n| u32::try_from(n).ok()).ok_or(Refusal::Limit)?;
    let along = |i: usize| {
        match (points.get(i), points.get(i + 1)) {
            (Some(&from), Some(&to)) => unit(sub(to, from)),
            _ => None,
        }
        .ok_or(Refusal::Invalid)
    };
    let first = along(0)?;
    let seed = if first[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let normal = unit(sub(seed, first.map(|c| c * dot(seed, first)))).ok_or(Refusal::Invalid)?;
    let side = Vec3::from(first).cross(normal.into()).to_array();
    let mut offsets: Vec<[f64; 3]> = (0..sides)
        .map(|k| {
            let angle = std::f64::consts::TAU * f64::from(k) / f64::from(sides);
            let (c, s) = (radius * angle.cos(), radius * angle.sin());
            [c * normal[0] + s * side[0], c * normal[1] + s * side[1], c * normal[2] + s * side[2]]
        })
        .collect();
    let count = points.len();
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for (i, &centre) in points.iter().enumerate() {
        if i > 0 && i + 1 < count {
            let (before, after) = (along(i - 1)?, along(i)?);
            let halving = unit(add(before, after)).ok_or(Refusal::Invalid)?;
            let lean = dot(before, halving);
            if !lean.is_finite() || lean <= 0. {
                return Err(Refusal::Invalid.into());
            }
            for offset in &mut offsets {
                let slide = dot(*offset, halving) / lean;
                let corner = sub(*offset, before.map(|c| c * slide));
                positions.push(add(centre, corner));
                *offset = sub(corner, after.map(|c| c * dot(corner, after)));
            }
        } else {
            positions.extend(offsets.iter().map(|&offset| add(centre, offset)));
        }
    }
    // Along each leg every corner of a ring lies ahead of its corner in the ring before. A
    // mitre slides corners back along the leg by an amount that grows with the radius; one
    // that slides a corner past the other end of its leg folds the wall back through itself.
    let mut folded = None;
    let mut widest = f64::INFINITY;
    for i in 0..count - 1 {
        let (Some(&from), Some(&to)) = (points.get(i), points.get(i + 1)) else {
            return Err(Refusal::Invalid.into());
        };
        let (way, leg) = (along(i)?, dot(sub(to, from), sub(to, from)).sqrt());
        for k in 0..sides as usize {
            let (Some(&a), Some(&b)) = (positions.get(i * sides as usize + k), positions.get((i + 1) * sides as usize + k)) else {
                return Err(Refusal::Invalid.into());
            };
            let span = dot(sub(b, a), way);
            if leg > span {
                widest = widest.min(radius * leg / (leg - span));
            }
            if span <= 0. && folded.is_none() {
                folded = Some((numbers.get(i).copied().unwrap_or(i), leg));
            }
        }
    }
    if let Some((from, leg_mm)) = folded {
        // Down to whole micrometres, so that the radius named is one that builds.
        return Err(TubeRefusal::MitrePastLeg { from, leg_mm, radius_mm: (widest * 1000.).floor() / 1000. });
    }
    let ring = |i: usize, k: u32| (i as u32) * sides + k % sides.max(1);
    for i in 0..count - 1 {
        for k in 0..sides {
            let (a, b, c, d) = (ring(i, k), ring(i, k + 1), ring(i + 1, k + 1), ring(i + 1, k));
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
    }
    let last = count - 1;
    let start = u32::try_from(positions.len()).map_err(|_| Refusal::Limit)?;
    let end = start.checked_add(1).ok_or(Refusal::Limit)?;
    positions.push(head);
    positions.push(tail);
    for k in 0..sides {
        triangles.push([start, ring(0, k + 1), ring(0, k)]);
        triangles.push([end, ring(last, k), ring(last, k + 1)]);
    }
    if !positions.iter().flatten().all(|x| x.is_finite()) {
        return Err(Refusal::Invalid.into());
    }
    Ok(Mesh::new(positions, triangles))
}

/// A sampled annular tube, using the same transported rings as [`tube`].
pub fn hollow_tube(path: &[[f64; 3]], radius: f64, inner_radius: f64, sides: u32) -> Result<Mesh, TubeRefusal> {
    if !radius.is_finite() || !inner_radius.is_finite() || inner_radius <= 0.0 || inner_radius >= radius {
        return Err(Refusal::Invalid.into());
    }
    let (mut positions, mut triangles) = tube(path, radius, sides)?.into_parts();
    let (inner_positions, inner_triangles) = tube(path, inner_radius, sides)?.into_parts();
    let cap_triangles = 2 * sides as usize;
    let walls = triangles.len().checked_sub(cap_triangles).ok_or(Refusal::Invalid)?;
    let points = positions.len().checked_sub(2).ok_or(Refusal::Invalid)?;
    if points < 2 * sides as usize || inner_positions.len() != positions.len() {
        return Err(Refusal::Invalid.into());
    }
    triangles.truncate(walls);
    positions.truncate(points);
    let offset = u32::try_from(points).map_err(|_| Refusal::Limit)?;
    offset.checked_mul(2).ok_or(Refusal::Limit)?;
    positions.extend_from_slice(inner_positions.get(..points).ok_or(Refusal::Invalid)?);
    triangles.extend(inner_triangles.get(..walls).ok_or(Refusal::Invalid)?.iter().map(|&[a, b, c]| [a + offset, c + offset, b + offset]));
    let last = offset.checked_sub(sides).ok_or(Refusal::Invalid)?;
    for k in 0..sides {
        let next = (k + 1) % sides.max(1);
        triangles.extend([
            [k, offset + next, next],
            [k, offset + k, offset + next],
            [last + k, last + next, offset + last + next],
            [last + k, offset + last + next, offset + last + k],
        ]);
    }
    Ok(Mesh::new(positions, triangles))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(sides: u32, radius: f64) -> f64 {
        0.5 * f64::from(sides) * radius * radius * (std::f64::consts::TAU / f64::from(sides)).sin()
    }

    #[test]
    fn a_sharp_tube_bend_preserves_the_outgoing_section() {
        let along = [0.5, 0., -3_f64.sqrt() / 2.];
        let end = [100. * along[0], 0., 100. + 100. * along[2]];
        let mesh = tube(&[[0.; 3], [0., 0., 100.], end], 4., 8).unwrap();
        assert!(mesh.is_closed());
        for p in &mesh.positions()[16..24] {
            let offset = Vec3::from(*p) - Vec3::from(end);
            assert!((offset.length() - 4.).abs() < 1e-12, "{offset:?}");
            assert!(offset.dot(along.into()).abs() < 1e-12);
        }
    }

    #[test]
    fn invalid_tube_inputs_do_not_produce_nonfinite_facets() {
        for radius in [f64::NAN, f64::INFINITY] {
            assert_eq!(tube(&[[0.; 3], [0., 0., 10.]], radius, 8), Err(Refusal::Invalid.into()));
        }
        assert_eq!(tube(&[[0.; 3], [0., 0., f64::NAN]], 1., 8), Err(Refusal::Invalid.into()));
        assert_eq!(tube(&[[0.; 3], [0., 0., 10.]], 1., u32::MAX), Err(Refusal::Limit.into()));
        assert_eq!(tube(&[[0.; 3], [0., 0., 10.], [0.; 3]], 1., 8), Err(Refusal::Invalid.into()));
    }

    #[test]
    fn a_bend_whose_mitre_reaches_past_a_leg_is_refused_with_the_radius_that_builds() {
        // A 150° bend slides the corners of a 4 mm ring 4 sin 75° / cos 75° = 14.93 mm along
        // each leg: past the far end of a 5 mm one, which would fold the wall through itself.
        let along = [0.5, 0., -3_f64.sqrt() / 2.];
        let path = |leg: f64| [[0.; 3], [0., 0., leg], [leg * along[0], 0., leg + leg * along[2]]];
        let Err(TubeRefusal::MitrePastLeg { leg_mm, radius_mm, .. }) = tube(&path(5.), 4., 8) else {
            panic!("a folded wall built");
        };
        assert!((leg_mm - 5.).abs() < 1e-12);
        let builds = 5. * 4. / (4. * 75_f64.to_radians().sin() / 75_f64.to_radians().cos());
        assert!(radius_mm <= builds && builds - radius_mm < 1e-3, "{radius_mm} for {builds}");
        assert!(tube(&path(5.), radius_mm, 8).unwrap().is_closed());
        assert!(matches!(tube(&path(5.), radius_mm + 1e-3, 8), Err(TubeRefusal::MitrePastLeg { .. })));
        assert!(matches!(hollow_tube(&path(5.), 4., 3., 8), Err(TubeRefusal::MitrePastLeg { .. })));
        // Legs that hold the mitre keep the bend.
        assert!(hollow_tube(&path(100.), 4., 3., 8).unwrap().is_closed());
    }

    #[test]
    fn tubes_are_closed_and_follow_their_paths() {
        for end in [[0.0_f64, 0.0, 1000.0], [1000.0, 0.0, 0.0], [300.0, -400.0, 1200.0]] {
            let straight = tube(&[[0.0; 3], end], 4.0, 8).unwrap();
            assert!(straight.is_closed());
            assert!((straight.volume_mm3() - area(8, 4.0) * Vec3::from(end).length()).abs() < 1e-6);
        }
        let bent = tube(&[[0.0; 3], [0.0, 0.0, 500.0], [300.0, 0.0, 500.0]], 4.0, 8).unwrap();
        let (low, high) = bent.bounds().unwrap();
        assert!(low[2].abs() < 1e-9 && (high[0] - 300.0).abs() < 1e-9);
        assert!((high[1] - low[1] - 8.0).abs() < 1.0);
        assert!((bent.volume_mm3() - area(8, 4.0) * 800.0).abs() < 1e-6);
        let hollow = hollow_tube(&[[0.0; 3], [0.0, 0.0, 1000.0]], 4.0, 3.0, 8).unwrap();
        assert!(hollow.is_closed());
        assert!((hollow.volume_mm3() - (area(8, 4.0) - area(8, 3.0)) * 1000.0).abs() < 1e-6);
        assert_eq!(hollow_tube(&[[0.0; 3], [0.0, 0.0, 1.0]], 4.0, 4.0, 8), Err(Refusal::Invalid.into()));
    }
}
