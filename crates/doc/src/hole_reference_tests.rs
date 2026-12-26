//! The body and the face a hole's reference edges are looked for on (#39304): measuring only what
//! the boxes let near the hole finds what measuring every face of every body found.

use super::*;
use crate::kernel;
use crate::kernel::profiles::{ProfileCurve, extrude_curves};

/// The nearest face of `b` within `reach` of `p`, every face measured.
fn face_by_every_face(b: &ModelBody, p: Vec3, reach: f64) -> Option<(f64, usize)> {
    let mut near: Option<(f64, usize)> = None;
    for f in 0..b.body.face_count() {
        if let Ok(Some(hit)) = b.body.closest_to_point(&[f], &[], p.into())
            && near.is_none_or(|(d, _)| hit.distance < d)
        {
            near = Some((hit.distance, f));
        }
    }
    near.filter(|(d, _)| *d <= reach)
}

/// [`body_for`] as it was before it went by boxes: every face of every body measured.
fn body_by_every_face<'a>(st: &'a ModelState, p: Vec3, edges: &[Vec3]) -> Option<&'a ModelBody> {
    let near: Vec<(f64, &ModelBody)> = st.bodies.iter().filter_map(|b| face_by_every_face(b, p, f64::INFINITY).map(|(d, _)| (d, b))).collect();
    let nearest = near.iter().map(|(d, _)| *d).min_by(f64::total_cmp)?;
    let tied: Vec<&ModelBody> = near.iter().filter(|(d, b)| *d <= nearest + tie(b)).map(|(_, b)| *b).collect();
    let has_edges = |b: &ModelBody| {
        let reach = (b.body.size() * 1e-2).max(1e-3);
        edges.iter().all(|q| matches!(b.body.nearest_edge(*q, tie(b)), Ok(Some((_, d))) if d <= reach))
    };
    tied.iter().find(|b| has_edges(b)).or(tied.first()).copied()
}

/// Two plates that touch at x = 10, a block that overlaps both, a turned plate, a ball, a rod and
/// an open tube (a surface body) that stands on the first plate.
fn parts() -> ModelState {
    let plate = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 4.0)).unwrap();
    let turned = kernel::transform(&plate, Vec3::new(14.0, 2.0, 5.0), Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0), 0.5).unwrap();
    let corners = [[2.0, 2.0, 4.0], [8.0, 2.0, 4.0], [8.0, 8.0, 4.0], [2.0, 8.0, 4.0]];
    let sides: Vec<ProfileCurve> =
        corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, z)| ProfileCurve::Line { start: *a, end: *z }).collect();
    let mut state = ModelState::default();
    for (name, body) in [
        ("Left", plate),
        ("Right", kernel::box_solid(Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 4.0)).unwrap()),
        ("Across", kernel::box_solid(Vec3::new(5.0, 5.0, 2.0), Vec3::new(15.0, 13.0, 7.5)).unwrap()),
        ("Turned", turned),
        ("Ball", kernel::sphere(Vec3::new(22.0, 5.0, 7.5), 3.0).unwrap()),
        ("Rod", kernel::cylinder(Vec3::new(0.0, 13.0, 0.0), Vec3::Z, 2.0, 9.0).unwrap()),
        ("Tube", extrude_curves(&sides, [0.0, 0.0, 1.0], 3.5, false).unwrap()),
    ] {
        state.bodies.push(ModelBody::new(name.into(), body, 1));
    }
    state
}

#[test]
fn the_boxes_find_the_body_and_face_every_face_measured_finds() {
    let state = parts();
    let picks = [vec![], vec![Vec3::new(20.0, 5.0, 4.0)], vec![Vec3::new(0.0, 5.0, 4.0)]];
    let mut found = std::collections::BTreeSet::new();
    for x in [0.0, 5.0, 10.0, 15.0, 22.0] {
        for y in [0.0, 5.0, 10.0, 13.0] {
            for z in [0.0, 4.0, 7.5] {
                let p = Vec3::new(x, y, z);
                for edges in &picks {
                    let body = body_for(&state, p, edges).unwrap().map(|b| b.name.clone());
                    assert_eq!(body, body_by_every_face(&state, p, edges).map(|b| b.name.clone()), "{p:?} {edges:?}");
                    found.extend(body);
                }
                for b in &state.bodies {
                    for reach in [tie(b), 1.0, 5.0, f64::INFINITY] {
                        assert_eq!(nearest_exact_face(b, p, reach).unwrap(), face_by_every_face(b, p, reach), "{} {p:?} {reach}", b.name);
                    }
                }
            }
        }
    }
    // The points are no good if they all lie on one part.
    assert!(found.len() >= 4, "{found:?}");
}
