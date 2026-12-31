//! Sew a rectangular law atlas using the chart transitions as topology.
//! A span boundary inside one chart has no edge or vertex in the B-rep.

use crate::{
    Body, KernelError, Result, guard,
    sew::{PartEdge, PartFace, PartUse, Parts, assemble},
};
use cad_geom::{
    law::{Recipe, SplineFace, fit},
    vec_geom::Vec3Geom,
};
use solidcore_record::{
    Vec3,
    brep::{Curve, Curve2, Surface},
};
use std::collections::BTreeMap;

type Key = [i8; 3];
type Point = [f64; 3];
const TOL: f64 = 1e-7;

fn invalid() -> KernelError {
    KernelError::Invalid("law surface: inconsistent chart boundary".into())
}

struct Shell {
    vertices: BTreeMap<Key, u32>,
    pending: BTreeMap<(Key, Key), u32>,
    parts: Parts,
}

impl Shell {
    fn vertex(&mut self, key: Key, p: &mut Point) -> Result<u32> {
        let next = u32::try_from(self.parts.vertices.len()).map_err(|_| invalid())?;
        let index = *self.vertices.entry(key).or_insert(next);
        if index == next {
            self.parts.vertices.push(*p);
        }
        let q = *self.parts.vertices.get(index as usize).ok_or_else(invalid)?;
        if Vec3::from(*p).dist(q.into()) > TOL {
            return Err(invalid());
        }
        *p = q;
        Ok(index)
    }

    // The pcurve always follows the stored edge, even when the face loop
    // traverses it backwards. Control row equality then proves its lift.
    fn side(&mut self, [a, b]: [Key; 2], mut uv: [[f64; 2]; 2], knots: &[f64], mut row: Vec<&mut Point>) -> Result<PartUse> {
        let from = self.vertex(a, row.first_mut().ok_or_else(invalid)?)?;
        let to = self.vertex(b, row.last_mut().ok_or_else(invalid)?)?;
        let (edge, forward) = if let Some(index) = self.pending.remove(&(b, a)) {
            let stored = self.parts.edges.get(index as usize).ok_or_else(invalid)?;
            let Curve::Spline { knots: existing, points } = &stored.curve else { return Err(invalid()) };
            if existing != knots || points.len() != row.len() || stored.vertices != [to, from] {
                return Err(invalid());
            }
            for (p, &q) in row.into_iter().rev().zip(points) {
                if Vec3::from(*p).dist(q.into()) > TOL {
                    return Err(invalid());
                }
                *p = q;
            }
            uv.reverse();
            (index, false)
        } else {
            let index = u32::try_from(self.parts.edges.len()).map_err(|_| invalid())?;
            if self.pending.insert((a, b), index).is_some() {
                return Err(invalid());
            }
            let points = row.into_iter().map(|p| *p).collect();
            self.parts.edges.push(PartEdge {
                curve: Curve::Spline { knots: knots.to_vec(), points },
                nurbs: None,
                interval: [0., 1.],
                vertices: [from, to],
            });
            (index, true)
        };
        Ok(PartUse { edge, forward, given: Some(Curve2::Spline { knots: vec![0., 0., 1., 1.], points: uv.to_vec() }) })
    }

    fn add(&mut self, face: SplineFace) -> Result<()> {
        let SplineFace { corners: [a, b, c, d], u_knots, v_knots, mut points } = face;
        let [p, q, r, s] = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        let sides = vec![
            self.side([a, b], [p, q], &u_knots, points.iter_mut().filter_map(|v| v.first_mut()).collect())?,
            self.side([b, c], [q, r], &v_knots, points.last_mut().ok_or_else(invalid)?.iter_mut().collect())?,
            self.side([c, d], [r, s], &u_knots, points.iter_mut().rev().filter_map(|v| v.last_mut()).collect())?,
            self.side([d, a], [s, p], &v_knots, points.first_mut().ok_or_else(invalid)?.iter_mut().rev().collect())?,
        ];
        self.parts.faces.push(PartFace { surface: Surface::Spline { u_knots, v_knots, points }, forward: true, loops: vec![sides] });
        Ok(())
    }
}

/// Convert an explicit span grid to a fitted solid. Kernel queries see
/// B-splines. The caller owns the tolerance check for its choice of grid.
pub fn law_surface(recipe: Recipe, counts: [u16; 2]) -> Result<Body> {
    guard("law surface", || {
        let mut shell = Shell {
            vertices: BTreeMap::new(),
            pending: BTreeMap::new(),
            parts: Parts { vertices: Vec::new(), edges: Vec::new(), faces: Vec::new(), tolerance: TOL },
        };
        for face in fit(recipe, counts).map_err(|e| KernelError::Invalid(format!("law surface: {e:?}")))? {
            shell.add(face)?;
        }
        if !shell.pending.is_empty() {
            return Err(invalid());
        }
        let assembled = assemble(shell.parts, true)?;
        let brep = solidcraft_smlib::Brep::from_record(&assembled.brep, true).map_err(|e| crate::smlib_error("law surface", e))?;
        crate::native::body_from_smlib(&brep)
    })
}
