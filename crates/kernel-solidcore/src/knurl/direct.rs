//! Full-length direct construction after `simple_stock` has certified the stock.

use super::*;

#[derive(Clone, Copy)]
enum Origin {
    Land,
    Cap(usize),
    Groove(GrooveFace),
}

type Made = (Body, Vec<Option<GrooveFace>>, History);

pub(super) fn build(band: &Band, simple: &SimpleStock, profile: Profile, tolerance: f64) -> Result<Made> {
    let (result, origins) = full_length(band, profile)?;
    let faces = origins
        .iter()
        .map(|&origin| match origin {
            Origin::Land => Ok(stock_face(band.face, Change::Split)),
            Origin::Cap(end) => Ok(stock_face(*simple.caps.get(end).ok_or_else(|| invalid("missing cap ancestry"))?, Change::Modified)),
            Origin::Groove(r) => Ok(FaceProv { origins: vec![FaceOrigin::Profile { segment: r.segment() }], change: Change::Generated }),
        })
        .collect::<Result<Vec<_>>>()?;
    let edges = crate::history::edge_faces(result.record())
        .into_iter()
        .enumerate()
        .map(|(e, faces)| {
            let origin = rim_origin(&result, e, &faces, &origins, band, tolerance);
            let edges = if let Some(edge) = origin {
                vec![EdgeOrigin::Edge { operand: 0, edge }]
            } else if let [a, b] = faces.as_slice() {
                let side = |i: &usize| faces_of(&origins, band, simple, *i);
                match (side(a), side(b)) {
                    (Some(a), Some(b)) if a != b => vec![EdgeOrigin::meet(a, b)],
                    _ => Vec::new(),
                }
            } else {
                Vec::new()
            };
            EdgeProv { faces, origins: edges }
        })
        .collect();
    let roles = origins.into_iter().map(|o| if let Origin::Groove(r) = o { Some(r) } else { None }).collect();
    let history = History { operands: 1, faces, edges };
    Ok((result, roles, history))
}

fn stock_face(face: usize, change: Change) -> FaceProv {
    FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face }], change }
}

fn faces_of(origins: &[Origin], band: &Band, simple: &SimpleStock, face: usize) -> Option<FaceOrigin> {
    let id = match *origins.get(face)? {
        Origin::Land => band.face,
        Origin::Cap(end) => *simple.caps.get(end)?,
        Origin::Groove(r) => return Some(FaceOrigin::Profile { segment: r.segment() }),
    };
    Some(FaceOrigin::Face { operand: 0, face: id })
}

fn rim_origin(result: &Body, edge: usize, adjacent: &[usize], origins: &[Origin], band: &Band, tolerance: f64) -> Option<usize> {
    let origin = |i| origins.get(i).copied();
    let [a, b] = adjacent else { return None };
    let end = match (origin(*a)?, origin(*b)?) {
        (Origin::Cap(end), Origin::Land) | (Origin::Land, Origin::Cap(end)) => end,
        _ => return None,
    };
    let circle = exact_circle(result, edge)?;
    if !circle_on(&band.frame, band.radius, tolerance, &circle) {
        return None;
    }
    let z = if end == 0 { 0.0 } else { band.height };
    if (band.frame.height(circle.center) - z).abs() > tolerance {
        return None;
    }
    let rim = band.rims.get(end)?;
    let [edge] = rim.edges.as_slice() else { return None };
    Some(*edge)
}

fn groove(profile: Profile, index: usize, side: SideOfGroove) -> Origin {
    Origin::Groove(GrooveFace { count: profile.count(), index: index as u32, side })
}

fn full_length(band: &Band, profile: Profile) -> Result<(Body, Vec<Origin>)> {
    let result = extrude(&band.frame, profile.transverse_profile(), [0.0, band.height])?;
    let history = result.history().ok_or_else(|| invalid("the direct extrusion returned no construction ancestry"))?;
    let roles = history
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [FaceOrigin::Cap { end }] => Ok(Origin::Cap(usize::from(*end))),
            [FaceOrigin::Profile { segment }] => Ok(match segment % 3 {
                0 => groove(profile, segment / 3, SideOfGroove::FirstFlank),
                1 => groove(profile, segment / 3, SideOfGroove::SecondFlank),
                _ => Origin::Land,
            }),
            _ => Err(invalid("the direct extrusion face has ambiguous ancestry")),
        })
        .collect::<Result<_>>()?;
    Ok((result, roles))
}
