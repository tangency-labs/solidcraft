//! A sweep's orientation from the faces its path lies on ([`sweep_over_faces`]): solidcore's
//! stations ([`cad_geom::normal_frames`]), with the faces' nearest points and normals read here
//! from the body's exact faces.

use cad_geom::normal_frames::{Foot, NormalsRefused, StationsError, Stretch, one_normal, stations_on_faces};
use solidcore_ops::measure::FaceBall;
use solidcore_record::Vec3;
use std::f64::consts::PI;

use crate::body::Body;
use crate::{KernelError, PathSeg, PointPath, Result, SweepOrientation};

/// How far (mm) a path may be from the faces a sweep keeps its profile's angle to.
pub const PATH_ON_FACES: f64 = 0.01;

/// The orientation of a sweep along `path` that keeps its profile at a fixed angle to the faces
/// `faces` of `body` (indexes in its face order), on which the path has to lie. Along faces of one
/// normal it is that direction's ([`SweepOrientation::Direction`]), and otherwise the stations
/// where the section stands ([`SweepOrientation::Stations`]), for this path alone. `twist` is the
/// twist the sweep adds (radians), which its stations have to follow too.
///
/// # Errors
/// [`KernelError::Invalid`] for a path further than [`PATH_ON_FACES`] from the faces, with its
/// furthest point and how far that is, a stretch over a narrow slot included; one along an edge
/// between two of the faces; a normal that jumps where the path has no corner; a sharp edge crossed
/// at a slant; a path too long to be followed so closely; no faces, or a face index past the
/// body's. The kernel's failure measuring the faces.
pub fn sweep_over_faces(body: &Body, faces: &[usize], path: &[PathSeg], twist: f64) -> Result<SweepOrientation> {
    if path.is_empty() || path.len() > 1000 {
        return Err(KernelError::Invalid("the path needs 1…1000 segments".into()));
    }
    if faces.is_empty() || faces.iter().any(|f| *f >= body.face_count()) {
        return Err(KernelError::Invalid("a sweep square to faces needs the faces its path lies on".into()));
    }
    let runs = crate::smlib_sweeps::path_runs(path)?;
    let boxes = body.face_boxes();
    let mut bends = std::collections::BTreeMap::new();
    let feet = |stretches: &[Stretch]| feet_on(body, faces, boxes.as_deref(), stretches, &mut bends);
    let stations = stations_on_faces(path, &runs, twist, PATH_ON_FACES, feet).map_err(|e| match e {
        StationsError::Refused(why) => refusal(why),
        StationsError::Faces(e) => e,
    })?;
    Ok(match one_normal(&stations) {
        Some(n) => SweepOrientation::Direction(n),
        None => SweepOrientation::Stations(stations),
    })
}

/// [`sweep_over_faces`] along a path through 3D sketch curves.
///
/// # Errors
/// As [`sweep_over_faces`], and a path with a point that is not finite.
pub fn sweep_over_faces_point_path(body: &Body, faces: &[usize], path: &PointPath, twist: f64) -> Result<SweepOrientation> {
    sweep_over_faces(body, faces, &crate::point_path::path_segs(path)?, twist)
}

/// What each of `faces` near each of `stretches` of the path says about it: every face within
/// [`PATH_ON_FACES`] of the point by its box, and where there is none, all of them, for how far the
/// point is. `bends` keeps the tightest bend of the faces the kernel has no
/// bound of the normal for.
fn feet_on(
    body: &Body,
    faces: &[usize],
    boxes: Option<&[solidcraft_geom::Aabb3]>,
    stretches: &[Stretch],
    bends: &mut std::collections::BTreeMap<usize, f64>,
) -> Result<Vec<Vec<Foot>>> {
    let mut asked: Vec<(usize, usize, Vec3)> = Vec::new();
    for (i, Stretch { at: p, .. }) in stretches.iter().enumerate() {
        let near = |f: &&usize| boxes.and_then(|b| b.get(**f)).is_none_or(|b| b.distance_to(*p) <= PATH_ON_FACES);
        let before = asked.len();
        asked.extend(faces.iter().filter(near).map(|f| (i, *f, *p)));
        if asked.len() == before {
            asked.extend(faces.iter().map(|f| (i, *f, *p)));
        }
    }
    let pairs: Vec<(usize, [f64; 3])> = asked.iter().map(|(_, f, p)| (*f, (*p).into())).collect();
    let found = body.closest_on_faces(&pairs)?;
    let mut on = Vec::with_capacity(asked.len());
    let mut balls = Vec::with_capacity(asked.len());
    for ((i, face, _), c) in asked.iter().zip(found) {
        let (Some(c), Some(Stretch { at, tangent, half })) = (c, stretches.get(*i)) else { continue };
        // The ball that holds the stretch's feet.
        let radius = if *half > 0.0 { half + PATH_ON_FACES.min(c.distance + half) } else { 0.0 };
        on.push((*i, *face, c.distance, radius));
        balls.push(FaceBall { face: *face, on: c.to, centre: (*at).into(), radius, line: (*tangent * *half).into() });
    }
    let about = body.faces_in_balls(&balls)?;
    let mut out = vec![Vec::new(); stretches.len()];
    for ((i, face, distance, radius), ball) in on.into_iter().zip(about) {
        let Some(feet) = out.get_mut(i) else { continue };
        feet.push(match ball {
            None => Foot { distance, normal: None, room: 0.0, beside: f64::INFINITY, turn: PI },
            Some(ball) => {
                let turn = match ball.turn {
                    Some(turn) => turn,
                    None => 2.0 * radius * bend(body, face, bends)?,
                };
                Foot { distance, normal: Some(ball.normal.value.into()), room: ball.room, beside: ball.beside, turn: turn.min(PI) }
            }
        });
    }
    Ok(out)
}

/// The tightest bend of face `face` (1/mm), for a blend and an offset of one, of whose normals the
/// kernel proves no bound: [`crate::face_min_radius`], which looks for it in every span of the
/// face. Infinite where that finds no answer.
fn bend(body: &Body, face: usize, known: &mut std::collections::BTreeMap<usize, f64>) -> Result<f64> {
    if let Some(bend) = known.get(&face) {
        return Ok(*bend);
    }
    let bend = match crate::face_min_radius(body, face) {
        Ok(tightest) => tightest.map_or(0.0, |(radius, _)| 1.0 / radius),
        Err(e @ KernelError::Stopped(_)) => return Err(e),
        Err(_) => f64::INFINITY,
    };
    known.insert(face, bend);
    Ok(bend)
}

/// The words for why a sweep cannot follow the faces.
fn refusal(why: NormalsRefused) -> KernelError {
    let at = |p: Vec3| format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z);
    KernelError::Invalid(match why {
        NormalsRefused::Path => "the sweep path has no length, or a segment of it no direction".into(),
        NormalsRefused::Off { at: p, distance } if distance.is_finite() => format!(
            "the path leaves the picked faces: at {} it is {distance:.3} mm from them, and the most allowed is {PATH_ON_FACES} mm. Pick every face the path lies on, or draw the path on the faces",
            at(p)
        ),
        NormalsRefused::Off { at: p, .. } => format!("the distance of the path from the picked faces at {} can't be measured", at(p)),
        NormalsRefused::NoNormal { at: p } => format!("the picked face has no direction square to the path at {}", at(p)),
        NormalsRefused::AlongEdge { at: p } => {
            format!("the path runs along the edge between two of the picked faces at {}: pick only the face the profile stands on", at(p))
        }
        NormalsRefused::Jump { at: p, angle } => {
            format!("the picked faces meet at an angle of {:.2} deg at {}, where the path has no corner", angle.abs().to_degrees(), at(p))
        }
        NormalsRefused::TooFine { at: p } => format!(
            "the path can't be followed closely enough on the picked faces at {}: it runs too long along their border, or they bend too tightly there",
            at(p)
        ),
        NormalsRefused::Slant { at: p, angle } => format!(
            "the path crosses a sharp edge at a slant at {}: turned round the corner there, the profile would be {:.2} deg off the next face. The path has to cross the edge squarely",
            at(p),
            angle.abs().to_degrees()
        ),
    })
}
