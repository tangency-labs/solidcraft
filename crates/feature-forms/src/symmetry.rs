//! Stable partners are recorded when symmetry is enabled and survive sculpting: the mirror image of
//! each control, or the control one sector further around an axis.
use super::{Cage, Result, bad, key as edge_key};
use cad_geom::symmetry::{CircularAxis, MirrorPlane, SymmetryMap};
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

const PARTNER_TOLERANCE: f64 = 2e-6;
/// A direction this close to a coordinate axis is saved as that axis, so that the rounding of a
/// placement or a scale does not creep into the file.
const AXIS_NORMAL: f64 = 1e-12;
/// A plane or an axis this close to the Form's origin is saved as passing through it.
const AXIS_OFFSET: f64 = 1e-9;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Symmetry {
    /// The coordinate axis the mirror plane stands on, or the largest component of `normal` or of
    /// the direction of `circular`.
    pub axis: usize,
    /// How far the plane lies from the Form's origin along its normal.
    pub origin: f64,
    /// Unit normal of a plane that stands on no coordinate axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<Vec3>,
    /// The control each control is carried onto; its own for one on the plane or axis.
    pub partners: Vec<usize>,
    /// The axis the Form repeats around, instead of a plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circular: Option<Circular>,
}
/// `sectors` equal sectors around an axis.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Circular {
    /// The point of the axis nearest the Form's origin.
    pub point: Vec3,
    /// Unit direction.
    pub direction: Vec3,
    pub sectors: usize,
}
impl Symmetry {
    pub fn new(cage: &Cage, axis: usize) -> Result<Self> {
        Self::at(cage, axis, 0.0)
    }
    pub fn at(cage: &Cage, axis: usize, origin: f64) -> Result<Self> {
        Self { axis, origin, normal: None, partners: Vec::new(), circular: None }.rederive(cage)
    }
    /// The symmetry with partners that are known already.
    pub fn of(map: SymmetryMap, partners: Vec<usize>) -> Self {
        let direction: [f64; 3] = match map {
            SymmetryMap::Mirror(plane) => plane.normal().into(),
            SymmetryMap::Circular(turn) => turn.direction().into(),
        };
        let axis = (0..3).rev().max_by(|&a, &b| direction[a].abs().total_cmp(&direction[b].abs())).unwrap_or(0);
        let sense = direction[axis].signum();
        let aligned = (0..3).all(|i| i == axis || direction[i].abs() <= AXIS_NORMAL);
        match map {
            SymmetryMap::Mirror(plane) => {
                let offset = if plane.offset().abs() <= AXIS_OFFSET { 0.0 } else { plane.offset() };
                // `+ 0.0` saves a negative zero as zero.
                let (origin, normal) = if aligned { (offset * sense + 0.0, None) } else { (offset, Some(plane.normal())) };
                Self { axis, origin, normal, partners, circular: None }
            }
            SymmetryMap::Circular(turn) => {
                let mut own = [0.0; 3];
                own[axis] = sense;
                let turn = if turn.point().len() <= AXIS_OFFSET { turn.at(Vec3::ZERO) } else { turn };
                let turn = CircularAxis::new(turn.point(), own.into(), turn.sectors()).filter(|_| aligned).unwrap_or(turn);
                let circular = Some(Circular { point: turn.point(), direction: turn.direction(), sectors: turn.sectors() });
                Self { axis, origin: 0.0, normal: None, partners, circular }
            }
        }
    }
    /// The plane or the axis in the Form's frame.
    pub fn map(&self) -> Result<SymmetryMap> {
        let unit = |v: &Vec3| (v.len() - 1.0).abs() <= 1e-9;
        let own = [Vec3::X, Vec3::Y, Vec3::Z].get(self.axis).copied();
        match (own, self.circular) {
            (Some(_), Some(c)) if self.normal.is_none() && unit(&c.direction) => {
                CircularAxis::new(c.point, c.direction, c.sectors).map(SymmetryMap::Circular)
            }
            (Some(own), None) => {
                Some(self.normal.unwrap_or(own)).filter(unit).and_then(|n| MirrorPlane::new(n, self.origin)).map(SymmetryMap::Mirror)
            }
            _ => None,
        }
        .ok_or_else(|| bad("invalid symmetry plane"))
    }
    /// Which of the Form's own planes through its origin this mirrors about: 0 YZ, 1 XZ, 2 XY.
    pub fn own_plane(&self) -> Option<usize> {
        (self.normal.is_none() && self.origin == 0.0 && self.circular.is_none()).then_some(self.axis)
    }
    /// Which of the Form's own axes through its origin this repeats around, in the axis's own sense:
    /// 0 X, 1 Y, 2 Z. About the same line the other way round the copies follow each other the other
    /// way, so that is none of them. As [`Self::of`] saves it: a point and a direction that are an
    /// own axis but for their rounding are saved as that axis.
    pub fn own_axis(&self) -> Option<usize> {
        let circular = self.circular?;
        let own = [Vec3::X, Vec3::Y, Vec3::Z].get(self.axis)?;
        (circular.point == Vec3::ZERO && circular.direction == *own).then_some(self.axis)
    }
    /// How many steps from partner to partner lead back: 2 for a mirror, else one per sector.
    pub fn order(&self) -> usize {
        self.circular.map_or(2, |c| c.sectors)
    }
    /// The partner of `vertex`.
    pub fn image(&self, vertex: usize) -> Result<usize> {
        self.partners.get(vertex).copied().ok_or_else(|| bad("invalid symmetry partner"))
    }
    /// `vertex` and its copies, each once, from partner to partner.
    pub fn orbit(&self, vertex: usize) -> Result<Vec<usize>> {
        let mut out = vec![vertex];
        let mut v = self.image(vertex)?;
        while v != vertex {
            if out.len() >= self.order() {
                return Err(bad("invalid symmetry partner"));
            }
            out.push(v);
            v = self.image(v)?;
        }
        Ok(out)
    }
    /// Find the partners again in an edited cage, about the same plane or axis.
    pub fn rederive(&self, cage: &Cage) -> Result<Self> {
        cage.validate()?;
        let map = self.map()?;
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
            let q = map.point(p, 1);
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
    /// Where a point's partner belongs: its mirror image, or the point turned by one sector. Not
    /// finite for an invalid record, so every check against it fails.
    pub fn reflect(&self, p: Vec3) -> Vec3 {
        self.map().map_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN), |map| map.point(p, 1))
    }
    /// The same for a direction or displacement.
    pub fn reflect_vector(&self, v: Vec3) -> Vec3 {
        self.map().map_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN), |map| map.vector(v, 1))
    }
    /// Complete a logical face selection under the recorded vertex correspondence.
    pub fn mirror_face_selection(&self, faces: &[Vec<usize>], selected: &[usize]) -> Result<Vec<usize>> {
        let lookup: BTreeMap<BTreeSet<usize>, usize> =
            faces.iter().enumerate().filter(|(_, f)| !f.is_empty()).map(|(id, f)| (f.iter().copied().collect(), id)).collect();
        let mut out: BTreeSet<_> = selected.iter().copied().collect();
        for &id in selected {
            let face = faces.get(id).filter(|f| !f.is_empty()).ok_or_else(|| bad("select an existing logical face"))?;
            let mut reflected: BTreeSet<_> = face.iter().copied().collect();
            for _ in 1..self.order() {
                reflected = reflected.into_iter().map(|v| self.image(v)).collect::<Result<_>>()?;
                out.insert(*lookup.get(&reflected).ok_or_else(|| bad("logical face has no matching mirrored region"))?);
            }
        }
        Ok(out.into_iter().collect())
    }
    pub fn validate(&self, cage: &Cage) -> Result<()> {
        if self.map().is_err() || self.partners.len() != cage.points.len() {
            return Err(bad("invalid saved symmetry"));
        }
        // Every control leads back to itself after one step or after all of them.
        let broken = || bad("invalid saved symmetry partner");
        let mut seen = vec![false; self.partners.len()];
        for start in 0..self.partners.len() {
            let (mut v, mut steps) = (start, 0);
            while !std::mem::replace(seen.get_mut(v).ok_or_else(broken)?, true) {
                v = self.image(v)?;
                steps += 1;
            }
            if v != start || (steps > 1 && steps != self.order()) {
                return Err(broken());
            }
        }
        Ok(())
    }
    /// Checks a record that comes from outside: a saved one, or a browser reply. A circular record
    /// has to be the cage's own symmetry ([`Self::validate_reflection`]): `constrain` moves every
    /// edited control to where the record says it belongs. A mirror record is read as it always
    /// was, by its partners alone.
    pub fn validate_record(&self, cage: &Cage) -> Result<()> {
        if self.circular.is_some() { self.validate_reflection(cage) } else { self.validate(cage) }
    }
    /// Check that subdivision masks and positions are invariant under the symmetry.
    pub fn validate_reflection(&self, cage: &Cage) -> Result<()> {
        self.validate(cage)?;
        let map = self.map()?;
        let mirror = matches!(map, SymmetryMap::Mirror(_));
        let differ = |what: &str| bad(&format!("{what} must {}", if mirror { "be mirrored" } else { "repeat around the axis" }));
        for (i, &j) in self.partners.iter().enumerate() {
            if map.point(cage.point(i)?, 1).dist(cage.point(j)?) > PARTNER_TOLERANCE {
                return Err(differ("control positions"));
            }
        }
        let faces = cage.faces.iter().cloned().map(canonical_cycle).collect::<Result<BTreeSet<_>>>()?;
        for face in &cage.faces {
            let mut reflected = face.iter().map(|&v| self.image(v)).collect::<Result<Vec<_>>>()?;
            if mirror {
                if reflected == *face {
                    // A sheet face lying in the mirror plane is fixed pointwise.
                    continue;
                }
                reflected.reverse();
            }
            let reflected = canonical_cycle(reflected)?;
            if !faces.contains(&reflected) {
                return Err(differ("cage topology"));
            }
        }
        let vertices: BTreeMap<_, _> = cage.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect();
        let edges: BTreeMap<_, _> = cage.edge_creases.iter().map(|c| (edge_key(c.edge[0], c.edge[1]), c.sharpness)).collect();
        for (&i, &sharpness) in &vertices {
            if vertices.get(&self.image(i)?).copied().unwrap_or(0.0) != sharpness {
                return Err(differ("vertex creases"));
            }
        }
        for (&(a, b), &sharpness) in &edges {
            if edges.get(&edge_key(self.image(a)?, self.image(b)?)).copied().unwrap_or(0.0) != sharpness {
                return Err(differ("edge creases"));
            }
        }
        Ok(())
    }
    pub fn constrain(&self, cage: &Cage, targets: &mut BTreeMap<usize, Vec3>) -> Result<()> {
        self.validate(cage)?;
        let map = self.map()?;
        let given = targets.clone();
        for (&i, &p) in &given {
            let orbit = self.orbit(i)?;
            if orbit.iter().any(|&v| v > i && given.contains_key(&v)) {
                continue;
            }
            let target = if orbit.len() == 1 {
                map.project(p)
            } else {
                // Several moved copies meet at their mean.
                map.mean(orbit.iter().enumerate().filter_map(|(k, v)| Some((k, *given.get(v)?)))).unwrap_or(p)
            };
            targets.extend(orbit.into_iter().enumerate().map(|(k, v)| (v, map.point(target, k))));
        }
        Ok(())
    }
    /// Puts the copy Thicken made of a symmetric sheet on its partners' images: the first `sheet`
    /// points of `cage` are the sheet this symmetry belongs to, the next `sheet` their copies.
    /// The copy is solved for, so a sheet symmetric only to rounding can come out farther apart
    /// than the partner tolerance; each pair then goes to their mean, as [`Self::constrain`]
    /// does. A copy found symmetric as it is keeps its coordinates.
    pub fn align_copy(&self, cage: &mut Cage, sheet: usize) -> Result<()> {
        if self.partners.len() != sheet || cage.points.len() != sheet.saturating_mul(2) {
            return Err(bad("the copy does not match the symmetric sheet"));
        }
        if self.rederive(cage).and_then(|found| found.validate_reflection(cage)).is_ok() {
            return Ok(());
        }
        let mut paired = self.clone();
        paired.partners.extend(self.partners.iter().map(|&p| p + sheet));
        let mut targets = (sheet..2 * sheet).map(|i| Ok((i, cage.point(i)?))).collect::<Result<BTreeMap<_, _>>>()?;
        paired.constrain(cage, &mut targets)?;
        for (i, p) in targets {
            *cage.points.get_mut(i).ok_or_else(|| bad("invalid copied control"))? = p;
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
    fn a_thickened_sheet_symmetric_to_rounding_keeps_its_symmetry() {
        use cad_geom::det::DetMath;
        // 6 x 4 faces 2 mm wide, mirrored in x = 0, each coordinate off by up to 5e-7 mm: the
        // solved copy lands up to about 3e-6 from its partner's image, past the 2e-6 tolerance;
        // aligned, it is found symmetric again.
        let mut seed = 7_u64;
        let mut jitter = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 11) as f64 / (1_u64 << 53) as f64 - 0.5) * 1e-6
        };
        for case in 0..80 {
            let mut points = Vec::new();
            for j in 0..5 {
                for i in 0..7 {
                    let (x, y) = (2.0 * (i as f64 - 3.0), 2.0 * (j as f64 - 2.0));
                    let z = if case % 2 == 0 { 0.02 * (x * x + y * y) } else { 0.8 * (1.5 * x).det_cos() * (1.25 * y).det_cos() };
                    points.push(Vec3::new(x + jitter(), y + jitter(), z + jitter()));
                }
            }
            let faces = (0..4).flat_map(|j| (0..6).map(move |i| vec![j * 7 + i, j * 7 + i + 1, (j + 1) * 7 + i + 1, (j + 1) * 7 + i])).collect();
            let sheet = Cage { points, faces, ..Default::default() };
            let symmetry = Symmetry::new(&sheet, 0).unwrap();
            let mut thick = sheet.thicken(2.0, true).unwrap();
            symmetry.align_copy(&mut thick, sheet.points.len()).unwrap();
            let found = symmetry.rederive(&thick).unwrap_or_else(|error| panic!("case {case}: {error}"));
            found.validate_reflection(&thick).unwrap();
        }
    }
    #[test]
    fn a_flat_sheet_symmetric_within_the_tolerance_keeps_its_copy_as_thickened() {
        // Columns at x = -1, 0 and 1.0000005: mirrored within the partner tolerance. The flat
        // copy is found symmetric as it is, so it stays the sheet moved by the thickness, to the
        // bit, rather than going to the partners' mean of 1.00000025.
        let points = [0.0, 1.0].iter().flat_map(|&y| [-1.0, 0.0, 1.000_000_5].map(|x| Vec3::new(x, y, 0.0))).collect();
        let sheet = Cage { points, faces: vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4]], ..Default::default() };
        let symmetry = Symmetry::new(&sheet, 0).unwrap();
        let mut thick = sheet.thicken(2.0, true).unwrap();
        symmetry.align_copy(&mut thick, sheet.points.len()).unwrap();
        for (copy, source) in thick.points[6..].iter().zip(&sheet.points) {
            assert_eq!(*copy, *source + Vec3::Z * 2.0);
        }
    }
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
        let mirror = |normal, offset| Symmetry::of(SymmetryMap::Mirror(MirrorPlane::new(normal, offset).unwrap()), vec![0]);
        // Either sense of a coordinate axis is that axis, and a rounded zero is zero.
        let shape = |s: &Symmetry| (s.axis, s.origin, s.normal, s.own_plane());
        assert_eq!(shape(&mirror(-Vec3::Y, 3e-15)), (1, 0.0, None, Some(1)));
        assert_eq!(shape(&mirror(-Vec3::X, -5.0)), (0, 5.0, None, None));
        assert_eq!(serde_json::to_string(&mirror(-Vec3::Y, 0.0)).unwrap(), r#"{"axis":1,"origin":0.0,"partners":[0]}"#);
        let normal = Vec3::new(0.6, 0.0, -0.8);
        let tilted = mirror(normal, 2.0);
        assert_eq!(shape(&tilted), (2, 2.0, Some(normal), None));
        assert_eq!(serde_json::from_str::<Symmetry>(&serde_json::to_string(&tilted).unwrap()).unwrap(), tilted);
        assert_eq!(Symmetry::of(tilted.map().unwrap(), vec![0]), tilted);
        // Records no version writes: no unit vector, no such axis.
        for broken in [Symmetry { normal: Some(Vec3::X * 2.0), ..tilted.clone() }, Symmetry { axis: 3, ..tilted.clone() }] {
            assert!(broken.map().is_err() && !broken.reflect(Vec3::X).is_finite() && broken.rederive(&cage).is_err());
        }
    }
    #[test]
    fn axes_are_saved_in_their_simplest_form() {
        let cage = super::super::primitives::Parameters::default().build().unwrap();
        let turn = |point, direction| Symmetry::of(SymmetryMap::Circular(CircularAxis::new(point, direction, 3).unwrap()), vec![0]);
        // A direction that is a coordinate axis but for its rounding is that axis, in its sense.
        let circular = Circular { point: Vec3::new(4.0, 0.0, 0.0), direction: -Vec3::Z, sectors: 3 };
        let turned = turn(circular.point, Vec3::new(0.0, 1e-13, -1.0));
        assert_eq!((turned.axis, turned.origin, turned.normal, turned.circular), (2, 0.0, None, Some(circular)));
        assert_eq!((turned.own_plane(), turned.own_axis()), (None, None));
        // A rounded zero is zero, for an axis of the Form and for any other one.
        let tilted = Vec3::new(0.6, 0.0, -0.8);
        // Its own axis only in the axis's own sense: the other way round the copies follow the other way.
        for (direction, beside, own) in [(Vec3::Y, Vec3::X, Some(1)), (-Vec3::Y, Vec3::X, None), (tilted, Vec3::Y, None)] {
            let through = turn(beside * 3e-15, direction);
            assert_eq!((through.circular, through.own_axis()), (Some(Circular { point: Vec3::ZERO, direction, sectors: 3 }), own));
            assert!(serde_json::to_string(&through).unwrap().contains(r#""point":[0.0,0.0,0.0]"#));
        }
        let mirror = Symmetry::of(SymmetryMap::Mirror(MirrorPlane::new(tilted, 2.0).unwrap()), vec![0]);
        assert_eq!(mirror.own_axis(), None);
        let beside = turn(Vec3::new(4.0, 0.0, 3.0), tilted);
        for saved in [&turned, &beside] {
            assert_eq!(serde_json::from_str::<Symmetry>(&serde_json::to_string(saved).unwrap()).unwrap(), *saved);
            assert_eq!(Symmetry::of(saved.map().unwrap(), vec![0]), *saved);
        }
        // Records no version writes: two kinds at once, no unit vector, too many sectors, no such axis.
        for broken in [
            Symmetry { normal: Some(Vec3::X), ..turned.clone() },
            Symmetry { circular: Some(Circular { direction: Vec3::Z * 2.0, ..circular }), ..turned.clone() },
            Symmetry { circular: Some(Circular { sectors: 65, ..circular }), ..turned.clone() },
            Symmetry { axis: 3, ..turned.clone() },
        ] {
            assert!(broken.map().is_err() && !broken.reflect(Vec3::X).is_finite() && broken.rederive(&cage).is_err());
        }
    }
    /// What a saved circular record is read with. A cube of 20 mm, mirrored about YZ and repeating
    /// twice about Z: both leave z as it is, so a corner raised by 1.5e-6 mm misses its partner by
    /// that much. The partners a command finds there are found again, and pass; raised by 2.5e-6 mm
    /// they do not. Every control as its own partner leads back as it should and is no symmetry of
    /// the cube: its corners lie 10 mm from the plane and 14 mm from the axis. A record from
    /// outside is held to that only if it is circular.
    #[test]
    fn a_record_is_the_cages_symmetry_only_where_its_partners_lie() {
        let cage = super::super::primitives::Parameters { dimensions: [20.0; 3], segments: [1; 3], ..Default::default() }.build().unwrap();
        assert_eq!(cage.points.len(), 8);
        let turn = SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, 2).unwrap());
        for symmetry in [Symmetry::new(&cage, 0).unwrap(), Symmetry::of(turn, Vec::new()).rederive(&cage).unwrap()] {
            symmetry.validate_reflection(&cage).unwrap();
            let raised = |by: f64| {
                let mut cage = cage.clone();
                cage.points[0].z += by;
                cage
            };
            assert_eq!(symmetry.rederive(&raised(1.5e-6)).unwrap(), symmetry);
            symmetry.validate_reflection(&raised(1.5e-6)).unwrap();
            assert!(symmetry.rederive(&raised(2.5e-6)).is_err() && symmetry.validate_reflection(&raised(2.5e-6)).is_err());
            let own = Symmetry { partners: (0..8).collect(), ..symmetry.clone() };
            own.validate(&cage).unwrap();
            assert!(own.validate_reflection(&cage).unwrap_err().0.contains("control positions must"));
            // A record from outside: only the circular one is held to it.
            symmetry.validate_record(&cage).unwrap();
            assert_eq!(own.validate_record(&cage).is_err(), symmetry.circular.is_some());
            assert_eq!(symmetry.validate_record(&raised(2.5e-6)).is_err(), symmetry.circular.is_some());
        }
    }
    /// A quarter turn about Z carries (x, y) onto (-y, x).
    #[test]
    fn copies_around_an_axis_follow_the_moved_controls() {
        let cage = super::super::primitives::Parameters::default().build().unwrap();
        let turn = SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, 4).unwrap());
        let s = Symmetry::of(turn, Vec::new()).rederive(&cage).unwrap();
        s.validate_reflection(&cage).unwrap();
        let at = |x: f64, y: f64| cage.points.iter().position(|&p| p == Vec3::new(x, y, 20.0)).unwrap();
        let corners = [at(20.0, 20.0), at(-20.0, 20.0), at(-20.0, -20.0), at(20.0, -20.0)];
        assert_eq!((s.orbit(corners[0]).unwrap(), s.image(corners[3]).unwrap()), (corners.to_vec(), corners[0]));
        let moved = |targets: &[(usize, Vec3)], expected: &[(usize, Vec3)]| {
            let mut out = targets.iter().copied().collect();
            s.constrain(&cage, &mut out).unwrap();
            assert_eq!(out.len(), expected.len());
            assert!(expected.iter().all(|(v, p)| out[v].dist(*p) < 1e-12), "{out:?}");
        };
        let around = |x: f64, y: f64, z: f64| {
            let places = [Vec3::new(x, y, z), Vec3::new(-y, x, z), Vec3::new(-x, -y, z), Vec3::new(y, -x, z)];
            corners.into_iter().zip(places).collect::<Vec<_>>()
        };
        moved(&[(corners[0], Vec3::new(21.0, 25.0, 23.0))], &around(21.0, 25.0, 23.0));
        // Two copies moved out to 30 and 40 mm meet at 35 mm.
        moved(&[(corners[0], Vec3::new(30.0, 30.0, 20.0)), (corners[1], Vec3::new(-40.0, 40.0, 20.0))], &around(35.0, 35.0, 20.0));
        // A control on the axis moves along it only.
        moved(&[(at(0.0, 0.0), Vec3::new(3.0, -4.0, 30.0))], &[(at(0.0, 0.0), Vec3::new(0.0, 0.0, 30.0))]);
        let top = cage.faces.iter().position(|f| f.contains(&corners[0]) && f.contains(&at(0.0, 0.0))).unwrap();
        assert_eq!(s.mirror_face_selection(&cage.faces, &[top]).unwrap().len(), 4);
        // Partners that lead back too early, or never.
        for (from, to) in [(corners[1], corners[0]), (corners[0], at(0.0, 0.0))] {
            let mut broken = s.clone();
            broken.partners[from] = to;
            assert!(broken.validate(&cage).is_err());
        }
        let creased = cage.with_creases(&[], &[corners[0]], 2.0).unwrap();
        assert!(s.validate_reflection(&creased).unwrap_err().0.contains("vertex creases must repeat around the axis"));
    }
}
