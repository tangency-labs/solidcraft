//! A body's like features ([`solidcore::query::like_features`]) read from its record: its whole
//! round holes and bosses grouped by size, in the record's face numbers. Ops reads the record;
//! the rules are the kernel's.

use solidcore::query::like_features::{self as k, Rim, Wall};
use solidcore::Vec3;
use solidcore_record::brep::{Brep, Curve, Loop, Shell, Surface};

use crate::error::Result;

/// A whole round hole or boss of a record ([`k::RoundFeature`] in records' numbers).
#[derive(Clone, Debug, PartialEq)]
pub struct RoundFeature {
    /// Its faces (record face indices), ascending.
    pub faces: Vec<usize>,
    /// Its rims (record edge indices), ascending: the circles at its two levels, as many pieces
    /// as they are split into ([`k::RoundFeature::rims`]).
    pub rims: Vec<usize>,
    /// The axis point at its lower level along `axis`.
    pub origin: [f64; 3],
    /// The unit axis.
    pub axis: [f64; 3],
    /// The radius, mm.
    pub radius: f64,
    /// Its length along the axis, mm.
    pub length: f64,
    /// A hole rather than a boss.
    pub inward: bool,
}

/// The round features of `record`, grouped into like features by the kernel's rules at the
/// record's own tolerance ([`Brep::tolerance`]). The walls are the faces whose surface is a
/// cylinder, in face order; a face no shell uses, or whose NURBS form does not evaluate, is no
/// wall. A cylinder held only as a spline is not recognised here.
///
/// # Errors
///
/// The kernel's refusals ([`k::like_features`]): a record tolerance or number that is not
/// finite, an axis or circle normal of zero length.
pub fn like_features(record: &Brep) -> Result<Vec<Vec<RoundFeature>>> {
    let mut forward = vec![None; record.faces.len()];
    for shell in &record.shells {
        if let Shell::Faces { faces, .. } = shell {
            for f in faces {
                if let Some(slot @ None) = forward.get_mut(f.face as usize) {
                    *slot = Some(f.forward);
                }
            }
        }
    }
    let mut walls = Vec::new();
    for (i, face) in record.faces.iter().enumerate() {
        let Surface::Cylinder { frame, radius } = &face.surface else {
            continue;
        };
        let (Some(Some(forward)), Some(turns)) =
            (forward.get(i).copied(), crate::label::form_turns(face))
        else {
            continue;
        };
        let edges = face
            .loops
            .iter()
            .flat_map(|l| match l {
                Loop::Edges { edges } => edges.iter().map(|u| u.edge as usize).collect(),
                Loop::Vertex { .. } => Vec::new(),
            })
            .collect();
        // A cylinder's natural normal points away from its axis; the face is used on the side
        // `forward != turns`, so its outward normal points to the axis when they agree.
        walls.push(Wall {
            face: i,
            origin: vec(frame.origin),
            x: vec(frame.x_axis),
            y: vec(frame.y_axis),
            radius: *radius,
            inward: forward == turns,
            edges,
        });
    }
    let rims: Vec<Rim> = record
        .edges
        .iter()
        .map(|e| match &e.curve {
            Curve::Circle { frame, radius } => Rim::Circle {
                centre: vec(frame.origin),
                x: vec(frame.x_axis),
                y: vec(frame.y_axis),
                radius: *radius,
            },
            _ => Rim::Other,
        })
        .collect();
    let groups = k::like_features(&walls, &rims, record.tolerance).map_err(crate::error::status)?;
    Ok(groups
        .into_iter()
        .map(|g| {
            g.into_iter()
                .map(|f| RoundFeature {
                    faces: f.faces,
                    rims: f.rims,
                    origin: f.origin.to_array(),
                    axis: f.axis.to_array(),
                    radius: f.radius,
                    length: f.length,
                    inward: f.inward,
                })
                .collect()
        })
        .collect())
}

fn vec(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::{make_box, make_cylinder};
    use crate::boolean::{boolean, BooleanOp};

    /// A plate 60 × 20 × 8 with four through holes of radius 2, one of radius 3 and a boss of
    /// radius 2 standing 5 on its top: the four holes are one group, the bigger hole and the boss
    /// (a boss is no hole) are their own.
    #[test]
    fn a_plate_s_four_like_holes_are_one_group() {
        let mut plate = make_box([0.0, 0.0, 0.0], [60.0, 20.0, 8.0]).unwrap();
        for (x, r) in [
            (6.0, 2.0),
            (16.0, 2.0),
            (26.0, 3.0),
            (36.0, 2.0),
            (46.0, 2.0),
        ] {
            let tool = make_cylinder([x, 10.0, -1.0], r, 10.0).unwrap();
            plate = boolean(plate, tool, BooleanOp::Subtract).unwrap().unwrap();
        }
        let boss = make_cylinder([54.0, 10.0, 8.0], 2.0, 5.0).unwrap();
        plate = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
        let (record, _) = plate.to_record().unwrap();
        let groups = like_features(&record).unwrap();
        // Sizes to a micrometre: the boolean's rims sit on the box's faces to rounding.
        let um = |x: f64| (x * 1e3).round() as i64;
        let sizes: Vec<_> = groups
            .iter()
            .map(|g| (g.len(), um(g[0].radius), um(g[0].length), g[0].inward))
            .collect();
        assert_eq!(sizes.len(), 3, "{sizes:?}");
        assert!(sizes.contains(&(4, 2000, 8000, true)), "{sizes:?}");
        assert!(sizes.contains(&(1, 3000, 8000, true)), "{sizes:?}");
        assert!(sizes.contains(&(1, 2000, 5000, false)), "{sizes:?}");
        // Every hole's faces are cylinders of the record, each in one feature only.
        let mut faces: Vec<usize> = groups
            .iter()
            .flatten()
            .flat_map(|f| f.faces.clone())
            .collect();
        let n = faces.len();
        faces.sort_unstable();
        faces.dedup();
        assert_eq!(faces.len(), n);
        assert!(faces
            .iter()
            .all(|f| matches!(record.faces[*f].surface, Surface::Cylinder { .. })));
        // Each feature's rims are circles of its own radius about two centres, one its origin
        // (the kernel's own test checks the levels; ops computes no geometry).
        let at = |p: [f64; 3]| [um(p[0]), um(p[1]), um(p[2])];
        for f in groups.iter().flatten() {
            let mut centres = Vec::new();
            for &e in &f.rims {
                let Curve::Circle { frame, radius } = &record.edges[e].curve else {
                    panic!("rim {e} of {f:?} is not a circle");
                };
                assert_eq!(um(*radius), um(f.radius), "{f:?}");
                centres.push(at(frame.origin));
            }
            centres.sort_unstable();
            centres.dedup();
            assert_eq!(centres.len(), 2, "{f:?}");
            assert!(centres.contains(&at(f.origin)), "{f:?}");
        }
    }
}
