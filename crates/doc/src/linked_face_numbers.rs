//! The numbers the faces of a linked file go by (#39268).
//!
//! A STEP file names no faces, so a reference to one is `F<import>:face:<k>`, `k` its place in the
//! file. A new version of the file may list the same faces in another order. [`carry`] matches the
//! faces of the two versions by their exact geometry, so each face that is still there keeps its
//! number wherever it now stands in the file, and a face that is new gets a number no face had.

use serde::{Deserialize, Serialize};
use solidcraft_kernel::{Body, FaceSurface};

/// How far (mm) a face of the new version may lie from one of the old and still be the same: more
/// than the digits a STEP file leaves off its numbers, less than any change someone makes.
const SAME_FACE: f64 = 1e-4;

/// The numbers the faces of one body go by, by their place in the file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceNumbers {
    /// Each face's number. Empty: its place in the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<usize>,
    /// The first number no face of any version had, so that what refers to a face that is gone
    /// never finds another one.
    #[serde(default)]
    pub next: usize,
}

impl FaceNumbers {
    /// The number of the face at `place` in the file.
    pub fn of(&self, place: usize) -> usize {
        match self.faces.get(place) {
            Some(number) => *number,
            None if self.faces.is_empty() => place,
            // The file is read with more faces than when it was numbered.
            None => self.next.saturating_add(place - self.faces.len()),
        }
    }

    /// The numbers `faces`, kept only when they say more than the faces' places do.
    fn new(faces: Vec<usize>, next: usize) -> Self {
        if next == faces.len() && faces.iter().enumerate().all(|(place, number)| place == *number) { Self::default() } else { Self { faces, next } }
    }
}

/// What [`carry`] made of a body's faces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Carried {
    /// The numbers of the new version's faces.
    pub numbers: FaceNumbers,
    /// The numbers whose face is not the one it was: it moved or changed size and was found by its
    /// place in the file, or it is one of several pieces now, or it is gone.
    pub changed: Vec<usize>,
}

/// The numbers for the faces of `new`, the next version of `old`. `was` are the numbers `old`'s
/// file gave, and `old_numbers` the number of each face of `old` as it is held (`None` for a face
/// with none).
///
/// A face keeps its number when one face of the new version, and no other, lies on its surface and
/// over it. When none does, the face at its place in the file takes the number, if that one is new
/// and a surface of the same kind that faces the same way: a wall the new version moved.
pub fn carry(old: &Body, was: &FaceNumbers, old_numbers: &[Option<usize>], new: &Body) -> Carried {
    if old.same_content(new) {
        return Carried { numbers: was.clone(), changed: Vec::new() };
    }
    let count = new.face_count();
    let first_free = old_numbers.iter().flatten().map(|n| n.saturating_add(1)).fold(was.next.max(old_numbers.len()), usize::max);
    let met = Met::of(old, new);
    let mut numbers: Vec<Option<usize>> = vec![None; count];
    let mut changed = Vec::new();
    for (face, number) in old_numbers.iter().enumerate() {
        let Some(number) = *number else { continue };
        let found = met.partner(face);
        let place = || (0..count).find(|k| was.of(*k) == number).filter(|k| met.is_new(face, *k) && same_way(old, face, new, *k));
        if !matches!(found, Some((_, true))) {
            changed.push(number);
        }
        if let Some(slot) = found.map(|(k, _)| k).or_else(place).and_then(|k| numbers.get_mut(k)) {
            *slot = Some(number);
        }
    }
    let mut next = first_free;
    let faces = numbers
        .into_iter()
        .map(|number| {
            number.unwrap_or_else(|| {
                next = next.saturating_add(1);
                next - 1
            })
        })
        .collect();
    Carried { numbers: FaceNumbers::new(faces, next), changed }
}

/// Which faces of two bodies lie on one surface and over each other.
struct Met {
    /// For each old face, the new faces it meets, and whether each holds the other's inner point.
    by_old: Vec<Vec<(usize, bool)>>,
    /// For each new face, the old faces it meets, the same way.
    by_new: Vec<Vec<(usize, bool)>>,
}

impl Met {
    fn of(old: &Body, new: &Body) -> Self {
        let mut met = Self { by_old: vec![Vec::new(); old.face_count()], by_new: vec![Vec::new(); new.face_count()] };
        let on_new = under(old, new);
        let on_old = under(new, old);
        let holds = |rows: &[Vec<usize>], face: usize, other: usize| rows.get(face).is_some_and(|row| row.contains(&other));
        let mut pairs: Vec<(usize, usize)> = on_new.iter().enumerate().flat_map(|(o, row)| row.iter().map(move |n| (o, *n))).collect();
        pairs.extend(on_old.iter().enumerate().flat_map(|(n, row)| row.iter().map(move |o| (*o, n))));
        pairs.sort_unstable();
        pairs.dedup();
        for (o, n) in pairs {
            if !one_surface(old, o, new, n) {
                continue;
            }
            let both = holds(&on_new, o, n) && holds(&on_old, n, o);
            if let Some(row) = met.by_old.get_mut(o) {
                row.push((n, both));
            }
            if let Some(row) = met.by_new.get_mut(n) {
                row.push((o, both));
            }
        }
        met
    }

    /// The new face that old face `face` is now, and whether it is that one beyond doubt: no other
    /// face of either version meets the two. A face cut in pieces is the one piece that holds its
    /// inner point and whose own inner point it holds.
    fn partner(&self, face: usize) -> Option<(usize, bool)> {
        let row = self.by_old.get(face)?;
        if let [(new, _)] = row.as_slice()
            && self.by_new.get(*new).is_some_and(|back| back.len() == 1)
        {
            return Some((*new, true));
        }
        let new = only(row)?;
        (only(self.by_new.get(new)?) == Some(face)).then_some((new, false))
    }

    /// Whether neither old face `face` nor new face `new` meets any face of the other version.
    fn is_new(&self, face: usize, new: usize) -> bool {
        self.by_old.get(face).is_some_and(Vec::is_empty) && self.by_new.get(new).is_some_and(Vec::is_empty)
    }
}

/// The one face of `row` that holds the other's inner point and the other way round.
fn only(row: &[(usize, bool)]) -> Option<usize> {
    let mut both = row.iter().filter(|(_, both)| *both).map(|(face, _)| *face);
    both.next().filter(|_| both.next().is_none())
}

/// For each face of `from`, the faces of `onto` that a point inside it lies on.
fn under(from: &Body, onto: &Body) -> Vec<Vec<usize>> {
    let points: Vec<Option<cad_values::Vec3>> = match from.points_inside_faces() {
        Ok(points) => points.into_iter().map(Some).collect(),
        // A face the kernel places no point in: every point from the triangles instead.
        Err(_) => {
            let shown = crate::ModelBody::new(String::new(), from.clone(), 0);
            crate::naming::face_spots(&shown).into_iter().map(|spot| spot.map(|spot| spot.point)).collect()
        }
    };
    let known: Vec<cad_values::Vec3> = points.iter().flatten().copied().collect();
    let Ok(found) = onto.faces_within_each(&known, SAME_FACE) else { return vec![Vec::new(); points.len()] };
    let mut found = found.into_iter();
    points.iter().map(|point| point.and_then(|_| found.next()).unwrap_or_default()).collect()
}

/// Whether face `o` of `old` and face `n` of `new` lie on one surface, and face the same way when
/// it is a plane.
pub(crate) fn one_surface(old: &Body, o: usize, new: &Body, n: usize) -> bool {
    match (solidcraft_kernel::face_surface(old, o), solidcraft_kernel::face_surface(new, n)) {
        (Some(a), Some(b)) => {
            let sides = match (&a, &b) {
                (FaceSurface::Plane { normal: a, .. }, FaceSurface::Plane { normal: b, .. }) => aligned(a.vec(), b.vec(), false),
                _ => true,
            };
            sides && new.exact_bounds().is_ok_and(|region| solidcraft_kernel::same_surface(&a, &b, SAME_FACE, &region))
        }
        // A freeform surface: the same one as written.
        (None, None) => old.face_exact(o).zip(new.face_exact(n)).is_some_and(|(a, b)| solidcraft_kernel::same_exact_surface(&a, &b, SAME_FACE)),
        _ => false,
    }
}

/// Whether `a` and `b` run along one direction (within [`cad_geom::affine::PARALLEL_ANGLE`]),
/// either way along when `unsigned`.
fn aligned(a: cad_values::Vec3, b: cad_values::Vec3, unsigned: bool) -> bool {
    cad_geom::vector::directions_aligned(a.into(), b.into(), cad_geom::det::cos(cad_geom::affine::PARALLEL_ANGLE), unsigned)
}

/// Whether face `o` of `old` and face `n` of `new` are surfaces of one kind that face the same
/// way: planes with one outward normal, round faces about one direction.
fn same_way(old: &Body, o: usize, new: &Body, n: usize) -> bool {
    use FaceSurface::{Cone, Cylinder, Plane, Sphere, Torus};
    match (solidcraft_kernel::face_surface(old, o), solidcraft_kernel::face_surface(new, n)) {
        (Some(Plane { normal: a, .. }), Some(Plane { normal: b, .. })) => aligned(a.vec(), b.vec(), false),
        (Some(Cylinder { axis: a, .. }), Some(Cylinder { axis: b, .. }))
        | (Some(Cone { axis: a, .. }), Some(Cone { axis: b, .. }))
        | (Some(Torus { axis: a, .. }), Some(Torus { axis: b, .. })) => aligned(a.vec(), b.vec(), true),
        (Some(Sphere { .. }), Some(Sphere { .. })) | (None, None) => true,
        _ => false,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    fn block(min: [f64; 3], max: [f64; 3]) -> Body {
        solidcraft_kernel::box_solid(min.into(), max.into()).unwrap()
    }

    fn cut(from: &Body, tool: &Body) -> Body {
        solidcraft_kernel::boolean(from, tool, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
    }

    fn numbered(b: &Body) -> Vec<Option<usize>> {
        (0..b.face_count()).map(Some).collect()
    }

    fn face_at(b: &Body, p: [f64; 3]) -> usize {
        b.face_at_point(Vec3::from(p)).unwrap().unwrap()
    }

    /// The number each face at `points` of the new version goes by is the one it had, or `None`
    /// where that face is new.
    #[test]
    fn a_face_that_is_still_there_keeps_its_number_and_a_new_one_gets_its_own() {
        let old = block([0.0; 3], [40.0, 24.0, 10.0]);
        let new = cut(&old, &block([15.0, -1.0, 6.0], [25.0, 25.0, 11.0]));
        let carried = carry(&old, &FaceNumbers::default(), &numbered(&old), &new);
        for p in [[0.0, 12.0, 5.0], [40.0, 12.0, 5.0], [5.0, 12.0, 0.0], [5.0, 0.0, 5.0], [5.0, 24.0, 5.0]] {
            assert_eq!(carried.numbers.of(face_at(&new, p)), face_at(&old, p), "{p:?}");
        }
        // The slot cuts the top in two pieces: neither is the whole face it was.
        let top = face_at(&old, [5.0, 12.0, 10.0]);
        assert_eq!(carried.changed, [top]);
        // The slot's own faces have numbers no face had.
        for p in [[20.0, 12.0, 6.0], [15.0, 12.0, 8.0], [25.0, 12.0, 8.0]] {
            assert!(carried.numbers.of(face_at(&new, p)) >= old.face_count(), "{p:?}");
        }
        let mut all: Vec<usize> = (0..new.face_count()).map(|k| carried.numbers.of(k)).collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), new.face_count(), "one number each");

        // Back to the first version: the slot's numbers are gone for good.
        let by_face: Vec<_> = (0..new.face_count()).map(|k| Some(carried.numbers.of(k))).collect();
        let back = carry(&new, &carried.numbers, &by_face, &old);
        assert_eq!(back.numbers.of(face_at(&old, [0.0, 12.0, 5.0])), face_at(&old, [0.0, 12.0, 5.0]));
        assert!(back.numbers.next >= carried.numbers.next);
    }

    /// A wall that moved is found by its place in the file, and said to have changed.
    #[test]
    fn a_wall_that_moved_keeps_its_number_by_its_place() {
        let (old, new) = (block([0.0; 3], [60.0, 24.0, 10.0]), block([0.0; 3], [80.0, 24.0, 10.0]));
        let carried = carry(&old, &FaceNumbers::default(), &numbered(&old), &new);
        assert_eq!(carried.numbers, FaceNumbers::default());
        assert_eq!(carried.changed, [face_at(&old, [60.0, 12.0, 5.0])]);
    }

    #[test]
    fn numbers_past_the_faces_they_were_kept_for_are_new_ones() {
        let numbers = FaceNumbers { faces: vec![2, 0], next: 7 };
        assert_eq!([0, 1, 2, 3].map(|k| numbers.of(k)), [2, 0, 7, 8]);
        assert_eq!(FaceNumbers::default().of(3), 3);
        assert_eq!(FaceNumbers::new(vec![0, 1], 2), FaceNumbers::default());
        assert_eq!(FaceNumbers::new(vec![0, 1], 3).next, 3, "a face that went is remembered");
    }
}
