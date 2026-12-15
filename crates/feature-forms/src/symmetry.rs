//! Stable mirror partners are recorded when symmetry is enabled and survive sculpting.
use super::{Cage, Result, bad, key as edge_key};
use cad_geom::symmetry::MirrorPlane;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

const PARTNER_TOLERANCE: f64 = 2e-6;
/// A normal this close to a coordinate axis is saved as that axis, so that the rounding of a
/// placement or a scale does not creep into the file.
const AXIS_NORMAL: f64 = 1e-12;
/// A plane this close to the Form's origin is saved as passing through it.
const AXIS_OFFSET: f64 = 1e-9;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Symmetry {
    /// The coordinate axis the mirror plane stands on, or the largest component of `normal`.
    pub axis: usize,
    /// How far the plane lies from the Form's origin along its normal.
    pub origin: f64,
    /// Unit normal of a plane that stands on no coordinate axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<Vec3>,
    /// The mirror image of each control; its own for one on the plane.
    pub partners: Vec<usize>,
}
impl Symmetry {
    pub fn new(cage: &Cage, axis: usize) -> Result<Self> {
        Self::at(cage, axis, 0.0)
    }
    pub fn at(cage: &Cage, axis: usize, origin: f64) -> Result<Self> {
        Self { axis, origin, normal: None, partners: Vec::new() }.rederive(cage)
    }
    /// The symmetry with partners that are known already.
    pub fn of(plane: MirrorPlane, partners: Vec<usize>) -> Self {
        let normal: [f64; 3] = plane.normal().into();
        let axis = (0..3).rev().max_by(|&a, &b| normal[a].abs().total_cmp(&normal[b].abs())).unwrap_or(0);
        let aligned = (0..3).all(|i| i == axis || normal[i].abs() <= AXIS_NORMAL);
        let offset = if plane.offset().abs() <= AXIS_OFFSET { 0.0 } else { plane.offset() };
        // `+ 0.0` saves a negative zero as zero.
        let (origin, normal) = if aligned { (offset * normal[axis].signum() + 0.0, None) } else { (offset, Some(plane.normal())) };
        Self { axis, origin, normal, partners }
    }
    /// The plane in the Form's frame.
    pub fn plane(&self) -> Result<MirrorPlane> {
        let own = [Vec3::X, Vec3::Y, Vec3::Z].get(self.axis).copied();
        own.map(|own| self.normal.unwrap_or(own))
            .filter(|normal| (normal.len() - 1.0).abs() <= 1e-9)
            .and_then(|normal| MirrorPlane::new(normal, self.origin))
            .ok_or_else(|| bad("invalid symmetry plane"))
    }
    /// Which of the Form's own planes through its origin this mirrors about: 0 YZ, 1 XZ, 2 XY.
    pub fn own_plane(&self) -> Option<usize> {
        (self.normal.is_none() && self.origin == 0.0).then_some(self.axis)
    }
    /// Find the partners again in an edited cage, about the same plane.
    pub fn rederive(&self, cage: &Cage) -> Result<Self> {
        cage.validate()?;
        let plane = self.plane()?;
        let key = |p: Vec3| [p.x, p.y, p.z].map(|coordinate| (coordinate / PARTNER_TOLERANCE).floor() as i64);
        let mut lookup = BTreeMap::new();
        for (i, &p) in cage.points.iter().enumerate() {
            let bucket: &mut Vec<usize> = lookup.entry(key(p)).or_default();
            if bucket.iter().any(|&id| cage.points.get(id) == Some(&p)) {
                return Err(bad("symmetry cannot distinguish coincident cage vertices"));
            }
            if bucket.len() >= 32 {
                return Err(bad("too many cage vertices in one symmetry tolerance cell"));
            }
            bucket.push(i);
        }
        let mut out = Self { partners: Vec::with_capacity(cage.points.len()), ..self.clone() };
        for &p in &cage.points {
            let q = plane.reflect(p);
            if !q.is_finite() {
                return Err(bad("invalid reflected control point"));
            }
            let [x, y, z] = key(q);
            let neighbors = (-1_i64..=1).flat_map(|dx| {
                (-1_i64..=1).flat_map(move |dy| (-1_i64..=1).filter_map(move |dz| Some([x.checked_add(dx)?, y.checked_add(dy)?, z.checked_add(dz)?])))
            });
            let (i, _) = neighbors
                .filter_map(|cell| lookup.get(&cell))
                .flatten()
                .filter_map(|&i| Some((i, cage.points.get(i)?.dist(q))))
                .filter(|(_, distance)| *distance <= PARTNER_TOLERANCE)
                .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
                .ok_or_else(|| bad("no matching symmetry partner"))?;
            out.partners.push(i);
        }
        out.validate(cage)?;
        Ok(out)
    }
    /// The mirror image of a point. Not finite for an invalid record, so every check against it fails.
    pub fn reflect(&self, p: Vec3) -> Vec3 {
        self.plane().map_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN), |plane| plane.reflect(p))
    }
    /// The same for a direction or displacement.
    pub fn reflect_vector(&self, v: Vec3) -> Vec3 {
        self.plane().map_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN), |plane| plane.reflect_vector(v))
    }
    /// Complete a logical face selection under the recorded vertex correspondence.
    pub fn mirror_face_selection(&self, faces: &[Vec<usize>], selected: &[usize]) -> Result<Vec<usize>> {
        let lookup: BTreeMap<BTreeSet<usize>, usize> =
            faces.iter().enumerate().filter(|(_, f)| !f.is_empty()).map(|(id, f)| (f.iter().copied().collect(), id)).collect();
        let mut out: BTreeSet<_> = selected.iter().copied().collect();
        for &id in selected {
            let face = faces.get(id).filter(|f| !f.is_empty()).ok_or_else(|| bad("select an existing logical face"))?;
            let reflected =
                face.iter().map(|&v| self.partners.get(v).copied().ok_or_else(|| bad("invalid mirrored corner"))).collect::<Result<BTreeSet<_>>>()?;
            out.insert(*lookup.get(&reflected).ok_or_else(|| bad("logical face has no matching mirrored region"))?);
        }
        Ok(out.into_iter().collect())
    }
    pub fn validate(&self, cage: &Cage) -> Result<()> {
        if self.plane().is_err() || self.partners.len() != cage.points.len() {
            return Err(bad("invalid saved symmetry"));
        }
        for (i, &j) in self.partners.iter().enumerate() {
            if self.partners.get(j) != Some(&i) {
                return Err(bad("invalid saved mirror partner"));
            }
        }
        Ok(())
    }
    /// Check that subdivision masks and positions are invariant under reflection.
    pub fn validate_reflection(&self, cage: &Cage) -> Result<()> {
        self.validate(cage)?;
        let partner = |vertex: usize| self.partners.get(vertex).copied().ok_or_else(|| bad("invalid mirror partner"));
        for (i, &j) in self.partners.iter().enumerate() {
            if self.reflect(cage.point(i)?).dist(cage.point(j)?) > PARTNER_TOLERANCE {
                return Err(bad("control positions must be mirrored"));
            }
        }
        let faces = cage.faces.iter().cloned().map(canonical_cycle).collect::<Result<BTreeSet<_>>>()?;
        for face in &cage.faces {
            let mut reflected = face.iter().map(|&v| partner(v)).collect::<Result<Vec<_>>>()?;
            if reflected == *face {
                // A sheet face lying in the mirror plane is fixed pointwise.
                continue;
            }
            reflected.reverse();
            let reflected = canonical_cycle(reflected)?;
            if !faces.contains(&reflected) {
                return Err(bad("cage topology must be mirrored"));
            }
        }
        let vertices: BTreeMap<_, _> = cage.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect();
        let edges: BTreeMap<_, _> = cage.edge_creases.iter().map(|c| (edge_key(c.edge[0], c.edge[1]), c.sharpness)).collect();
        for (&i, &sharpness) in &vertices {
            if vertices.get(&partner(i)?).copied().unwrap_or(0.0) != sharpness {
                return Err(bad("vertex creases must be mirrored"));
            }
        }
        for (&(a, b), &sharpness) in &edges {
            if edges.get(&edge_key(partner(a)?, partner(b)?)).copied().unwrap_or(0.0) != sharpness {
                return Err(bad("edge creases must be mirrored"));
            }
        }
        Ok(())
    }
    pub fn constrain(&self, cage: &Cage, targets: &mut BTreeMap<usize, Vec3>) -> Result<()> {
        self.validate(cage)?;
        let given = targets.clone();
        for (&i, &p) in &given {
            let j = *self.partners.get(i).ok_or_else(|| bad("invalid symmetry vertex"))?;
            let q = given.get(&j).map_or(p, |&q| (p + self.reflect(q)) / 2.0);
            targets.insert(i, q);
            targets.insert(j, self.reflect(q));
        }
        Ok(())
    }
}

fn canonical_cycle(mut face: Vec<usize>) -> Result<Vec<usize>> {
    let first = face.iter().enumerate().min_by_key(|(_, vertex)| *vertex).map(|(index, _)| index).ok_or_else(|| bad("empty mirror face"))?;
    face.rotate_left(first);
    Ok(face)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partners_are_stable_and_center_vertices_stay_on_plane() {
        let c = super::super::primitives::Parameters::default().build().unwrap();
        let s = Symmetry::new(&c, 0).unwrap();
        let i = c.points.iter().position(|p| p.x > 1.0).unwrap();
        let j = s.partners[i];
        let mut values = BTreeMap::from([(i, c.points[i] + Vec3::new(2.0, 3.0, 4.0))]);
        s.constrain(&c, &mut values).unwrap();
        assert_eq!(values[&j], s.reflect(values[&i]));
        let i = c.points.iter().position(|p| p.x == 0.0).unwrap();
        let mut values = BTreeMap::from([(i, Vec3::new(9.0, 2.0, 3.0))]);
        s.constrain(&c, &mut values).unwrap();
        assert_eq!(values[&i].x, 0.0);
    }
    #[test]
    fn reflected_face_cycles_require_reversed_winding_and_matching_edges() {
        let mut cage = Cage {
            points: [-1.0, 1.0]
                .into_iter()
                .flat_map(|x| [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[y, z]| Vec3::new(x, y, z)))
                .collect(),
            faces: vec![vec![0, 1, 2, 3], vec![6, 5, 4, 7]],
            ..Default::default()
        };
        let symmetry = Symmetry::new(&cage, 0).unwrap();
        symmetry.validate_reflection(&cage).unwrap();
        for incorrect in [vec![4, 5, 6, 7], vec![4, 7, 5, 6]] {
            cage.faces[1] = incorrect;
            assert!(symmetry.validate_reflection(&cage).is_err());
        }
        cage.faces.truncate(1);
        cage.points.truncate(4);
        Symmetry::at(&cage, 0, -1.0).unwrap().validate_reflection(&cage).unwrap();
    }
    #[test]
    fn planes_are_saved_in_their_simplest_form() {
        let cage = super::super::primitives::Parameters::default().build().unwrap();
        let mirror = |normal, offset| Symmetry::of(MirrorPlane::new(normal, offset).unwrap(), vec![0]);
        // Either sense of a coordinate axis is that axis, and a rounded zero is zero.
        let shape = |s: &Symmetry| (s.axis, s.origin, s.normal, s.own_plane());
        assert_eq!(shape(&mirror(-Vec3::Y, 3e-15)), (1, 0.0, None, Some(1)));
        assert_eq!(shape(&mirror(-Vec3::X, -5.0)), (0, 5.0, None, None));
        assert_eq!(serde_json::to_string(&mirror(-Vec3::Y, 0.0)).unwrap(), r#"{"axis":1,"origin":0.0,"partners":[0]}"#);
        let normal = Vec3::new(0.6, 0.0, -0.8);
        let tilted = mirror(normal, 2.0);
        assert_eq!(shape(&tilted), (2, 2.0, Some(normal), None));
        assert_eq!(serde_json::from_str::<Symmetry>(&serde_json::to_string(&tilted).unwrap()).unwrap(), tilted);
        assert_eq!(Symmetry::of(tilted.plane().unwrap(), vec![0]), tilted);
        // Records no version writes: no unit vector, no such axis.
        for broken in [Symmetry { normal: Some(Vec3::X * 2.0), ..tilted.clone() }, Symmetry { axis: 3, ..tilted.clone() }] {
            assert!(broken.plane().is_err() && !broken.reflect(Vec3::X).is_finite() && broken.rederive(&cage).is_err());
        }
    }
}
